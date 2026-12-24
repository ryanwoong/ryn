use super::{Kind, Skill, valid_name};
use crate::{profile::Profile, workspace::Workspace};
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const LIMIT: u64 = 64 * 1024;
fn read(path: &Path) -> Option<String> {
    let f = File::from(
        openat2(
            CWD,
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .ok()?,
    );
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    f.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    (text.len() <= LIMIT as usize && !text.contains('\0')).then(|| text.replace("\r\n", "\n"))
}

fn parse(path: &Path, default_name: &str, source: &str) -> Option<Skill> {
    let text = read(path)?;
    let (header, body) = if let Some(rest) = text.strip_prefix("---\n") {
        let (yaml, body) = rest.split_once("\n---\n")?;
        (
            serde_yaml_ng::from_str::<serde_yaml_ng::Mapping>(yaml).ok()?,
            body.trim(),
        )
    } else {
        (Default::default(), text.trim())
    };
    let name = header
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(default_name);
    if !valid_name(name) || body.is_empty() {
        return None;
    }
    let issue = if header
        .get("user-invocable")
        .is_some_and(|v| v.as_bool() != Some(true))
    {
        Some("User invocation disabled".into())
    } else if let Some(key) = header.keys().filter_map(|k| k.as_str()).find(|k| {
        !matches!(
            *k,
            "name" | "description" | "argument-hint" | "license" | "metadata" | "user-invocable"
        )
    }) {
        Some(format!("Requires provider support for {key}").replace('\0', "�"))
    } else if [
        "!`",
        "!\n```",
        "${CLAUDE_",
        "$CLAUDE_",
        "$ARGUMENTS[",
        "```!",
    ]
    .iter()
    .any(|s| body.contains(s))
        || body
            .as_bytes()
            .windows(2)
            .any(|s| s[0] == b'$' && s[1].is_ascii_digit())
    {
        Some("Requires provider-specific expansion".into())
    } else {
        None
    };
    let description = header
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    Some(Skill {
        name: name.into(),
        source: format!("Portable · {source} · {}", crate::display_path(path)),
        description: crate::memory::clip(&description.replace(['\n', '\0'], " "), 500),
        id: format!("portable:{}", path.to_str()?),
        kind: Kind::Portable {
            body: body.into(),
            issue,
        },
    })
}

fn scan(out: &mut Vec<Skill>, dir: &Path, source: &str, depth: u8) {
    if depth == 0 || out.len() >= 1000 || !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(1000) {
        if out.len() >= 1000 {
            break;
        }
        let path = entry.path();
        let Some(file) = path.file_name().and_then(|f| f.to_str()) else {
            continue;
        };
        if file.starts_with('.') {
            continue;
        }
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if path.join("SKILL.md").is_file() {
            if let Some(item) = parse(&path.join("SKILL.md"), file, source) {
                out.push(item);
            }
        } else {
            scan(out, &path, source, depth - 1);
        }
    }
}

/// Claude Code and Codex list their own skills, so their chats show only
/// what the CLI reports. Ryn's skill folders belong to Ryn Native.
fn own(kind: Profile) -> bool {
    !matches!(kind, Profile::Claude | Profile::Codex)
}

pub fn roots(kind: Profile, config: &Path, project: Option<&Path>) -> Vec<PathBuf> {
    if !own(kind) {
        return vec![];
    }
    let mut roots = vec![config.join("skills")];
    roots.extend(project.map(|dir| dir.join(".ryn/skills")));
    roots
}

pub fn collect(kind: Profile, config: &Path, project: Option<&Path>, w: &Workspace) -> Vec<Skill> {
    let mut out = vec![];
    for root in roots(kind, config, project) {
        scan(&mut out, &root, "Ryn", 4);
    }
    if own(kind) {
        for root in &w.skill_dirs {
            scan(&mut out, root, "Custom", 4);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_metadata_and_compatibility() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("sample.md");
        for (front, body, available) in [
            (
                "description: |\n  Describe\n  this",
                "Text $ARGUMENTS",
                true,
            ),
            ("user-invocable: false", "Text", false),
            ("allowed-tools: Bash", "Text", false),
            ("context: fork", "Text", false),
            ("description: test", "!`hostname`", false),
        ] {
            fs::write(&path, format!("---\nname: demo\n{front}\n---\n{body}")).unwrap();
            let item = parse(&path, "other", "Test").unwrap();
            assert_eq!(item.name, "demo");
            assert_eq!(item.issue().is_none(), available);
        }
    }
    #[test]
    fn project_and_custom_skills_preserve_selection_and_permissions() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join(".ryn/skills");
        let extra = d.path().join("custom");
        let mut w = Workspace {
            skill_dirs: vec![extra.clone()],
            ..Default::default()
        };
        for dir in [&root, &extra] {
            let skill = dir.join("ryn-test-demo");
            fs::create_dir_all(&skill).unwrap();
            fs::write(
                skill.join("SKILL.md"),
                "---\nname: ryn-test-demo\ndescription: demo\n---\nReview $ARGUMENTS.",
            )
            .unwrap();
        }
        let find = |kind| {
            collect(kind, d.path(), Some(d.path()), &w)
                .into_iter()
                .filter(|s| s.name == "ryn-test-demo")
                .collect::<Vec<_>>()
        };
        // Claude and Codex chats list only what their own CLI reports.
        assert!(find(Profile::Claude).is_empty());
        assert!(find(Profile::Codex).is_empty());
        let items = find(Profile::Native);
        assert_eq!(items.len(), 2);
        let selected = &items[0];
        assert_ne!(selected.id, items[1].id);
        assert!(
            selected
                .expand("/ryn-test-demo some files")
                .unwrap()
                .ends_with("Review some files.")
        );
        w.hidden_skills.insert(selected.id.clone());
        w.save(d.path()).unwrap();
        let saved = Workspace::load(d.path()).unwrap();
        assert!(!selected.available(&saved));
        assert!(items[1].available(&saved));
    }

    #[test]
    fn scan_skips_links_and_large_files() {
        let d = tempfile::tempdir().unwrap();
        let skill = |name: &str| {
            let dir = d.path().join(name);
            fs::create_dir(&dir).unwrap();
            dir.join("SKILL.md")
        };
        let path = skill("sample");
        fs::write(&path, "plain").unwrap();
        std::os::unix::fs::symlink(&path, skill("link")).unwrap();
        fs::write(skill("huge"), vec![b'a'; LIMIT as usize + 1]).unwrap();
        let mut out = vec![];
        scan(&mut out, d.path(), "Test", 2);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "sample");
    }
}

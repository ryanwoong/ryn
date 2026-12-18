use crate::profile::Agent;
use std::{
    collections::HashSet,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const ERROR: &str = "Cannot access Secret Service. Install secret-tool and unlock your wallet.";

fn run(helper: &Path, action: &str, id: &str, value: Option<&str>) -> Result<String, String> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["-k", "1", "20"]).arg(helper).arg(action);
    if value.is_some() {
        command.arg("--label=ryn agent credential");
    }
    let mut child = command
        .args(["application", "ryn", "credential", id])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ERROR)?;
    if let Some(value) = value {
        let result = child.stdin.take().unwrap().write_all(value.as_bytes());
        if result.is_err() {
            let _ = child.wait();
            return Err(ERROR.into());
        }
    }
    let output = child.wait_with_output().map_err(|_| ERROR)?;
    if !output.status.success() {
        return Err(ERROR.into());
    }
    let mut text = String::from_utf8(output.stdout).map_err(|_| ERROR)?;
    if text.ends_with('\n') {
        text.pop();
    }
    if action == "lookup" && (text.is_empty() || text.contains('\0')) {
        return Err(ERROR.into());
    }
    Ok(text)
}

const TOOL: &str = "/usr/bin/secret-tool";

pub fn lookup(id: &str) -> Result<String, String> {
    run(Path::new(TOOL), "lookup", id, None)
}

pub type Changes = Vec<(String, String)>;

pub fn unused<'a>(before: &'a [Agent], after: &[Agent]) -> HashSet<&'a str> {
    fn keys(agents: &[Agent]) -> impl Iterator<Item = &str> {
        agents
            .iter()
            .filter_map(|a| a.custom.as_ref())
            .flat_map(|c| c.secrets.values().map(String::as_str))
    }
    let mut removed = keys(before).collect::<HashSet<_>>();
    for id in keys(after) {
        removed.remove(id);
    }
    removed
}

pub fn save(
    config: &Path,
    before: &[Agent],
    after: &[Agent],
    changes: Changes,
) -> Result<bool, String> {
    save_with(Path::new(TOOL), config, before, after, changes)
}

fn save_with(
    helper: &Path,
    config: &Path,
    before: &[Agent],
    after: &[Agent],
    changes: Changes,
) -> Result<bool, String> {
    Agent::validate(after)?;
    // Each replacement gets a new ID so a failed save leaves the old profile usable.
    let mut staged = Vec::<String>::new();
    let result = (|| {
        for (id, value) in changes {
            run(helper, "store", &id, Some(&value))?;
            staged.push(id);
        }
        Agent::save(config, after)
    })();
    if let Err(e) = result {
        for id in staged {
            let _ = run(helper, "clear", &id, None);
        }
        return Err(e);
    }
    let mut cleaned = true;
    for id in unused(before, after) {
        cleaned &= run(helper, "clear", id, None).is_ok();
    }
    Ok(cleaned)
}

pub fn save_provider(
    config: &Path,
    w: &crate::workspace::Workspace,
    new: &str,
    value: &str,
    old: &str,
) -> Result<(), String> {
    let changed = new != old;
    if changed && !new.is_empty() {
        run(Path::new(TOOL), "store", new, Some(value))?;
    }
    if let Err(e) = w.save(config) {
        if changed && !new.is_empty() {
            let _ = run(Path::new(TOOL), "clear", new, None);
        }
        return Err(e);
    }
    if changed && !old.is_empty() && !w.providers.values().any(|p| p.secret == old) {
        run(Path::new(TOOL), "clear", old, None)
            .map_err(|_| "Saved, but the previous key could not be removed from your wallet.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Config, Profile};
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn wallet_replacements_roll_back_and_removal_clears_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let helper = root.join("fake-wallet");
        fs::write(
            &helper,
            r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
case "$*" in *sensitive*) exit 1;; esac
case "$1" in
    store) cat > "$6";;
    lookup) cat "$5";;
    clear) rm "$5";;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let make = |id: &str| {
            [Agent {
                custom: Some(Config {
                    secrets: [("KEY".into(), id.into())].into(),
                    ..Default::default()
                }),
                ..Profile::Codex.into()
            }]
        };
        let id = gtk::glib::uuid_string_random().to_string();
        let replacement = gtk::glib::uuid_string_random().to_string();
        let before = make(&id);
        let changes = |id: &str| vec![(id.to_owned(), "sensitive".to_owned())];
        save_with(&helper, root, &[], &before, changes(&id)).unwrap();
        assert!(
            !fs::read_to_string(root.join("profiles.json"))
                .unwrap()
                .contains("sensitive")
        );
        assert_eq!(run(&helper, "lookup", &id, None).unwrap(), "sensitive");
        let invalid = root.join("profiles.json");
        assert!(
            save_with(
                &helper,
                &invalid,
                &before,
                &make(&replacement),
                changes(&replacement)
            )
            .is_err()
        );
        assert!(!root.join(&replacement).exists());
        assert_eq!(Agent::load(root).unwrap(), before);
        assert!(root.join(&id).exists());
        assert!(save_with(&helper, root, &before, &[], vec![]).unwrap());
        assert!(!root.join(&id).exists());
        assert!(save_with(Path::new("/bin/false"), root, &[], &before, changes(&id)).is_err());
        assert!(Agent::load(root).unwrap().is_empty());
    }
}

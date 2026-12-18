use crate::{
    profile::Agent,
    workspace::{Policy, Workspace},
};
use serde_json::{Value, json};

pub const TOOLS: &[(&str, &str)] = &[
    ("projects", "List projects and available profiles"),
    ("create_chat", "Start project work"),
    ("chats", "List assigned chats"),
    ("read_chat", "Read assigned chats"),
    ("send", "Send follow-ups"),
    ("stop", "Stop a turn"),
    ("unrelated", "Access other project chats"),
    ("history", "Search history"),
    ("recall", "Search memory"),
    ("remember", "Save a memory"),
    ("forget", "Remove a learned memory"),
    ("files", "Read project files"),
    ("write", "Write project files"),
    ("external", "Call external MCP tools"),
];
pub fn policy(w: &Workspace, a: &Agent, main: bool, name: &str) -> Policy {
    let default = match name {
        "projects" | "chats" | "read_chat" | "history" | "recall" => Policy::Allow,
        "files" if !main => Policy::Allow,
        "forget" => Policy::Deny,
        _ => Policy::Ask,
    };
    let base = a.options.permissions.get(name).copied().unwrap_or(default);
    if main {
        let role = w.permissions.get(name).copied();
        if a.options.permissions.contains_key(name)
            && (base == Policy::Deny || role == Some(Policy::Deny))
        {
            Policy::Deny
        } else if a.options.permissions.contains_key(name) && base == Policy::Ask {
            Policy::Ask
        } else {
            role.unwrap_or(base)
        }
    } else {
        base
    }
}
pub fn catalog(w: &Workspace, a: &Agent, main: bool, memory: bool) -> Vec<Value> {
    let mut out = vec![];
    let mut add = |name: &str, description: &str, fields: &[&str], required: &[&str]| {
        if policy(w, a, main, name) == Policy::Deny {
            return;
        }
        let props = fields
            .iter()
            .map(|k| (k.to_string(), json!({"type":"string"})))
            .collect::<serde_json::Map<_, _>>();
        out.push(json!({"name":format!("ryn_{name}"),"description":description,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}}));
    };
    if main {
        add(
            "projects",
            "Registered projects, defaults and profile names. Use the full project path.",
            &[],
            &[],
        );
        add(
            "create_chat",
            "Start work in a registered project. Omit profile and model to use project defaults.",
            &["project", "profile", "model", "message"],
            &["project", "message"],
        );
        add("chats", "List assigned chats and states.", &[], &[]);
        add("unrelated", "List other recent project chats.", &[], &[]);
        add(
            "read_chat",
            "Read the last messages of a chat by ID.",
            &["chat"],
            &["chat"],
        );
        add(
            "send",
            "Send instructions to an idle managed chat.",
            &["chat", "message"],
            &["chat", "message"],
        );
        add("stop", "Interrupt a managed chat.", &["chat"], &["chat"]);
    } else {
        add(
            "files",
            "Read a UTF-8 file or list a directory under this project. Use . to list the root.",
            &["path"],
            &["path"],
        );
        add(
            "write",
            "Create or replace a project file. Supply its complete contents.",
            &["path", "content"],
            &["path", "content"],
        );
    }
    add(
        "history",
        "Search this transcript for keywords. Orchestrators can specify a chat ID.",
        &["query", "chat"],
        &["query"],
    );
    if memory {
        add(
            "recall",
            "Find enabled memories in this scope by keyword.",
            &["query"],
            &["query"],
        );
        add(
            "remember",
            "Remember a preference or decision in this scope.",
            &["text"],
            &["text"],
        );
        add(
            "forget",
            "Forget an agent-learned note in this scope by ID.",
            &["id"],
            &["id"],
        );
    }
    out
}

use std::path::Path;

fn file_tool(root: &Path, path: &str, content: Option<&str>) -> std::io::Result<Value> {
    use rustix::fs::{Dir, Mode, OFlags, ResolveFlags, openat2};
    use std::{
        fs::File,
        io::{Read, Write},
        os::unix::fs::MetadataExt,
    };
    let root = File::open(root)?;
    let flags = if content.is_some() {
        OFlags::WRONLY | OFlags::CREATE
    } else {
        OFlags::RDONLY
    };
    let mode = if content.is_some() {
        Mode::RUSR | Mode::WUSR
    } else {
        Mode::empty()
    };
    let mut f = File::from(openat2(
        root,
        path,
        flags | OFlags::NONBLOCK | OFlags::CLOEXEC,
        mode,
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )?);
    let meta = f.metadata()?;
    if meta.is_dir() {
        let mut names = vec![];
        for entry in Dir::read_from(&f)?.take(200) {
            names.push(entry?.file_name().to_string_lossy().into_owned())
        }
        return Ok(json!(names));
    }
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(std::io::Error::other(
            "Only regular files without additional hard links are supported.",
        ));
    }
    if let Some(content) = content {
        f.set_len(0)?;
        f.write_all(content.as_bytes())?;
        Ok(json!("Saved"))
    } else {
        let mut data = Vec::new();
        f.take(12000).read_to_end(&mut data)?;
        Ok(json!(String::from_utf8_lossy(&data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Profile;
    #[test]
    fn files_are_confined_to_project() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("project");
        std::fs::create_dir(&p).unwrap();
        std::os::unix::fs::symlink(d.path(), p.join("escape")).unwrap();
        assert!(file_tool(&p, "escape/x", Some("bad")).is_err());
        assert!(file_tool(&p, "../x", Some("bad")).is_err());
        assert!(!d.path().join("x").exists());
        file_tool(&p, "ok", Some("good")).unwrap();
        assert_eq!(file_tool(&p, "ok", None).unwrap(), "good");
    }
    #[test]
    fn roles_cannot_override_profile_denials() {
        let mut agent = Agent::from(Profile::Claude);
        agent
            .options
            .permissions
            .insert("create_chat".into(), Policy::Deny);
        let mut w = Workspace::default();
        w.permissions.insert("create_chat".into(), Policy::Allow);
        for main in [true, false] {
            let tools = catalog(&w, &agent, main, false);
            assert!(
                !tools
                    .iter()
                    .any(|t| t["name"] == "ryn_create_chat" || t["name"] == "ryn_remember")
            );
        }
    }
}

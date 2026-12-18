use crate::{history::check_private_file, sqlite::Connection};
use std::path::Path;

pub const PAGE_SIZE: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Chats,
    Messages,
}

impl Table {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chats => "chats",
            Self::Messages => "messages",
        }
    }

    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Chats => &[
                "profile",
                "project_path",
                "updated_at",
                "id",
                "provider_session_id",
                "created_at",
            ],
            Self::Messages => &["role", "body", "chat_id", "position"],
        }
    }

    fn ordering(self) -> &'static str {
        match self {
            Self::Chats => "updated_at DESC, rowid DESC",
            Self::Messages => "chat_id, position",
        }
    }
}

pub struct Page {
    pub rows: Vec<Vec<String>>,
    pub total: usize,
    pub offset: usize,
    pub schema: String,
}

pub fn load(
    path: &Path,
    table: Table,
    search: &str,
    offset: usize,
) -> Result<Option<Page>, String> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    check_private_file(path)?;
    let db = Connection::open(path, true)?;
    db.query("BEGIN", &[])?;
    let name = table.name();
    let columns = table.columns();
    let schema = db
        .query(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name=?",
            &[name],
        )?
        .into_iter()
        .flatten()
        .next()
        .ok_or_else(|| format!("Missing table {name}"))?;
    let mut source = name.to_string();
    let mut args = Vec::new();
    if !search.is_empty() {
        source.push_str(" WHERE ");
        if let Some(id) = search.strip_prefix("chat_id=")
            && table == Table::Messages
        {
            source.push_str("chat_id = ?1");
            args.push(id);
        } else {
            let conditions = columns
                .iter()
                .map(|column| format!("instr(lower({column}), lower(?1)) > 0"))
                .collect::<Vec<_>>();
            source.push_str(&conditions.join(" OR "));
            args.push(search);
        }
    }
    let total: usize = db.query(&format!("SELECT count(*) FROM {source}"), &args)?[0][0]
        .parse()
        .map_err(|_| "Invalid row count")?;
    let offset = offset.min(total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
    let sql = format!(
        "SELECT {} FROM {source} ORDER BY {} LIMIT {PAGE_SIZE} OFFSET {offset}",
        columns.join(", "),
        table.ordering()
    );
    let rows = db.query(&sql, &args)?;
    Ok(Some(Page {
        rows,
        total,
        offset,
        schema,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Chat, History, Message};
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn opening_explorer_never_creates_or_repairs_the_database() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("ryn.db");
        assert!(load(&path, Table::Chats, "", 0).unwrap().is_none());
        assert!(!path.exists());
        fs::write(&path, []).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load(&path, Table::Messages, "", 0).is_err());
        assert_eq!(path.metadata().unwrap().len(), 0);
        History::open(root.path()).unwrap();
        assert_eq!(load(&path, Table::Chats, "", 0).unwrap().unwrap().total, 0);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(&path, Table::Chats, "", 0).is_err());
    }

    #[test]
    fn pages_search_and_related_messages_use_the_same_read_only_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("ryn.db");
        let history = History::open(root.path()).unwrap();
        let chat = Chat {
            id: "a".into(),
            folder: "/test/One".into(),
            profile: "Codex CCR".into(),
            native_id: "session".into(),
        };
        let messages = (0..=PAGE_SIZE)
            .map(|i| Message {
                position: i as i64,
                role: "user".into(),
                text: format!("What's next?\n{} {i}", "日本語".repeat(100)),
            })
            .collect::<Vec<_>>();
        history.store(&chat, &messages).unwrap();
        let second = Chat {
            id: "b".into(),
            profile: "Claude".into(),
            ..chat
        };
        history
            .store(
                &second,
                &[Message {
                    position: 0,
                    role: "assistant".into(),
                    text: "100%_done".into(),
                }],
            )
            .unwrap();
        let before = fs::read(&path).unwrap();
        let browse = |table, search, offset| load(&path, table, search, offset).unwrap().unwrap();
        let chats = browse(Table::Chats, "codex", 0);
        assert_eq!(chats.total, 1);
        assert_eq!(chats.rows[0][0], "Codex CCR");
        assert!(chats.schema.contains("provider_session_id"));
        let first = browse(Table::Messages, "chat_id=a", 0);
        assert_eq!(first.total, PAGE_SIZE + 1);
        assert_eq!(first.rows.len(), PAGE_SIZE);
        assert_eq!(first.rows[0][1], messages[0].text);
        assert!(first.schema.contains("REFERENCES chats"));
        let last = browse(Table::Messages, "chat_id=a", PAGE_SIZE);
        assert_eq!(last.rows.len(), 1);
        assert_eq!(last.rows[0][1], messages[PAGE_SIZE].text);
        assert_eq!(browse(Table::Messages, "%_", PAGE_SIZE).offset, 0);
        assert_eq!(browse(Table::Messages, "%_", 0).total, 1);
        assert_eq!(browse(Table::Messages, "what's", 0).total, PAGE_SIZE + 1);
        assert_eq!(browse(Table::Messages, "' OR 1=1 --", 0).total, 0);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

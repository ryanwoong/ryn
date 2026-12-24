use crate::sqlite::Connection;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

pub struct History(pub(crate) Connection);

#[derive(Debug)]
pub struct Chat {
    pub id: String,
    pub folder: String,
    pub profile: String,
    pub native_id: String,
}

#[derive(Debug, PartialEq)]
pub struct Message {
    pub position: i64,
    pub role: String,
    pub text: String,
}

pub struct TerminalProfile {
    pub agent: String,
    pub kind: String,
    pub model: String,
    pub effort: String,
}

pub struct Summary {
    pub id: String,
    pub folder: String,
    pub profile: String,
    pub title: String,
    pub updated: String,
    pub managed: bool,
    pub archived: bool,
    pub agent_id: String,
    pub native_id: String,
    pub terminal: Option<TerminalProfile>,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn check_private_file(path: &Path) -> Result<(), String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return Err("Expected a private ryn.db file (mode 600)".into());
    }
    Ok(())
}

impl History {
    pub fn open(data: &Path) -> Result<Self, String> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(data)
            .map_err(|e| e.to_string())?;
        let path = data.join("ryn.db");
        match fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                check_private_file(&path)?;
            }
            Err(e) => return Err(e.to_string()),
        }
        let db = Connection::open(&path, false)?;
        db.query("PRAGMA foreign_keys = ON", &[])?;
        db.query("PRAGMA secure_delete = ON", &[])?;
        db.query(
            "CREATE TABLE IF NOT EXISTS chats (
            id TEXT PRIMARY KEY, project_path TEXT NOT NULL, profile TEXT NOT NULL,
            provider_session_id TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()),
            updated_at INTEGER NOT NULL DEFAULT (unixepoch())
        )",
            &[],
        )?;
        db.query(
            "CREATE TABLE IF NOT EXISTS messages (
            chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
            position INTEGER NOT NULL, role TEXT NOT NULL CHECK(role IN ('user','assistant')),
            body TEXT NOT NULL, PRIMARY KEY(chat_id, position)
        ) WITHOUT ROWID",
            &[],
        )?;
        db.query(
            "CREATE TABLE IF NOT EXISTS terminal_profiles (
                chat TEXT PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE,
                agent TEXT NOT NULL, kind TEXT NOT NULL, model TEXT NOT NULL, effort TEXT NOT NULL
            )",
            &[],
        )?;
        db.query(
            "CREATE TABLE IF NOT EXISTS archived_chats (
                chat TEXT PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE
            )",
            &[],
        )?;
        db.query(
            "CREATE TABLE IF NOT EXISTS chat_titles (
                chat TEXT PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE,
                title TEXT NOT NULL
            )",
            &[],
        )?;
        db.query(
            "CREATE TABLE IF NOT EXISTS message_thinking (
                chat_id TEXT NOT NULL, position INTEGER NOT NULL, chain TEXT NOT NULL,
                PRIMARY KEY(chat_id, position),
                FOREIGN KEY(chat_id, position) REFERENCES messages(chat_id, position) ON DELETE CASCADE
            ) WITHOUT ROWID",
            &[],
        )?;
        // Where each chat sits in its project's sidebar list. It has no foreign
        // key so a new chat keeps its place before its first message is saved.
        db.query(
            "CREATE TABLE IF NOT EXISTS chat_order (
                chat TEXT PRIMARY KEY, project TEXT NOT NULL, position INTEGER NOT NULL
            )",
            &[],
        )?;
        // Chats whose steps were looked up in their provider's session files.
        db.query(
            "CREATE TABLE IF NOT EXISTS trace_imports (
                chat TEXT PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE
            )",
            &[],
        )?;
        crate::memory::install(&db)?;
        crate::branches::install(&db)?;
        Ok(Self(db))
    }

    pub fn store(&self, chat: &Chat, batch: &[Message]) -> Result<(), String> {
        self.store_batch(chat, batch, None)
    }

    pub fn store_batch(
        &self,
        chat: &Chat,
        batch: &[Message],
        terminal: Option<&TerminalProfile>,
    ) -> Result<(), String> {
        if batch.is_empty() {
            return Ok(());
        }
        let db = &self.0;
        db.query("BEGIN IMMEDIATE", &[])?;
        let result = (|| {
            db.query(
                "INSERT INTO chats (id,project_path,profile,provider_session_id) VALUES (?,?,?,?)
                      ON CONFLICT(id) DO UPDATE SET updated_at=unixepoch()",
                &[&chat.id, &chat.folder, &chat.profile, &chat.native_id],
            )?;
            if let Some(t) = terminal {
                db.query(
                    "INSERT OR IGNORE INTO terminal_profiles(chat,agent,kind,model,effort) VALUES(?,?,?,?,?)",
                    &[&chat.id, &t.agent, &t.kind, &t.model, &t.effort],
                )?;
            }
            for message in batch {
                db.query(
                    "INSERT INTO messages (chat_id,position,role,body) VALUES (?,?,?,?)
                          ON CONFLICT(chat_id,position) DO UPDATE SET body=excluded.body",
                    &[
                        &chat.id,
                        &message.position.to_string(),
                        &message.role,
                        &message.text,
                    ],
                )?;
            }
            db.query("COMMIT", &[])?;
            Ok(())
        })();
        if result.is_err() {
            let _ = db.query("ROLLBACK", &[]);
        }
        result
    }

    /// Saves the reasoning and tool steps behind an assistant message.
    pub fn save_thinking(&self, chat: &str, position: i64, chain: &str) -> Result<(), String> {
        self.0.query(
            "INSERT INTO message_thinking(chat_id,position,chain) VALUES(?,?,?)
             ON CONFLICT(chat_id,position) DO UPDATE SET chain=excluded.chain",
            &[chat, &position.to_string(), chain],
        )?;
        Ok(())
    }

    /// Saves the steps behind a message if it is saved; true when it is.
    pub fn save_steps(&self, chat: &str, position: &str, chain: &str) -> Result<bool, String> {
        let rows = self.0.query(
            "INSERT INTO message_thinking(chat_id,position,chain)
             SELECT chat_id, position, ?3 FROM messages WHERE chat_id=?1 AND position=?2
             ON CONFLICT(chat_id,position) DO UPDATE SET chain=excluded.chain RETURNING position",
            &[chat, position, chain],
        )?;
        Ok(!rows.is_empty())
    }

    /// The saved thinking chains of a chat's messages from `first` on.
    pub fn thinking(
        &self,
        chat: &str,
        first: i64,
    ) -> Result<std::collections::HashMap<i64, String>, String> {
        self.0
            .query(
                "SELECT position,chain FROM message_thinking WHERE chat_id=? AND position>=?",
                &[chat, &first.to_string()],
            )?
            .into_iter()
            .map(|mut row| {
                let chain = row.pop().unwrap_or_default();
                Ok((
                    row[0].parse().map_err(|_| "Invalid message position")?,
                    chain,
                ))
            })
            .collect()
    }

    pub fn title(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .query("SELECT title FROM chat_titles WHERE chat=?", &[id])?
            .pop()
            .map(|mut row| row.remove(0)))
    }

    /// The chat's first message on one line, as the sidebar names an untitled chat.
    pub fn subject(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .query(
                "SELECT substr(body,1,120) FROM messages WHERE chat_id=? ORDER BY position LIMIT 1",
                &[id],
            )?
            .pop()
            .map(|row| one_line(&row[0]))
            .filter(|text| !text.is_empty()))
    }

    /// Each project's sidebar order, as chat IDs from top to bottom.
    pub fn order(
        &self,
    ) -> Result<std::collections::HashMap<std::path::PathBuf, Vec<String>>, String> {
        let mut order = std::collections::HashMap::<_, Vec<_>>::new();
        for mut row in self.0.query(
            "SELECT project, chat FROM chat_order ORDER BY project, position",
            &[],
        )? {
            let chat = row.pop().unwrap_or_default();
            order.entry(row.remove(0).into()).or_default().push(chat);
        }
        Ok(order)
    }

    /// Replaces a project's sidebar order with `chats`, top to bottom.
    pub fn set_order(&self, project: &str, chats: &[String]) -> Result<(), String> {
        let db = &self.0;
        db.query("BEGIN IMMEDIATE", &[])?;
        let result = (|| {
            db.query("DELETE FROM chat_order WHERE project=?", &[project])?;
            for (position, chat) in chats.iter().enumerate() {
                db.query(
                    "INSERT INTO chat_order(chat,project,position) VALUES(?,?,?)
                     ON CONFLICT(chat) DO UPDATE SET project=excluded.project, position=excluded.position",
                    &[chat, project, &position.to_string()],
                )?;
            }
            db.query("COMMIT", &[])?;
            Ok(())
        })();
        if result.is_err() {
            let _ = db.query("ROLLBACK", &[]);
        }
        result
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<bool, String> {
        let rows = self.0.query(
            "INSERT INTO chat_titles(chat,title) SELECT id,?2 FROM chats WHERE id=?1
             ON CONFLICT(chat) DO UPDATE SET title=excluded.title RETURNING chat",
            &[id, title],
        )?;
        Ok(!rows.is_empty())
    }

    /// Moves the chats saved in folder `from` to `to`, after the folder moved.
    /// Their agents start new sessions there, since a session belongs to its
    /// folder. Returns how many chats moved.
    pub fn move_folder(&self, from: &str, to: &str) -> Result<usize, String> {
        let db = &self.0;
        let ids = db.query("SELECT id FROM chats WHERE project_path=?", &[from])?;
        db.query("BEGIN IMMEDIATE", &[])?;
        let result = (|| {
            for row in &ids {
                let id = &row[0];
                db.query("UPDATE chats SET project_path=? WHERE id=?", &[to, id])?;
                db.query("UPDATE ryn_runs SET remote='' WHERE chat=?", &[id])?;
                // Steps can't be looked up in the old folder's session files.
                db.query(
                    "INSERT INTO trace_imports(chat) VALUES(?) ON CONFLICT DO NOTHING",
                    &[id],
                )?;
            }
            db.query(
                "UPDATE chat_order SET project=? WHERE project=?",
                &[to, from],
            )?;
            db.query("COMMIT", &[])?;
            Ok(ids.len())
        })();
        if result.is_err() {
            let _ = db.query("ROLLBACK", &[]);
        }
        result
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> Result<(), String> {
        let sql = if archived {
            "INSERT INTO archived_chats(chat) VALUES(?) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM archived_chats WHERE chat=?"
        };
        self.0.query(sql, &[id])?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Summary>, String> {
        let rows = self.0.query(
            "SELECT id, project_path, profile,
            coalesce(n.title, (SELECT substr(body,1,120) FROM messages WHERE chat_id=chats.id ORDER BY position LIMIT 1)),
            strftime('%Y-%m-%d  %H:%M',updated_at,'unixepoch','localtime'),
            r.chat IS NOT NULL, provider_session_id,
            t.agent, t.kind, t.model, t.effort, a.chat IS NOT NULL, coalesce(r.agent,t.agent)
            FROM chats LEFT JOIN terminal_profiles t ON t.chat=chats.id
            LEFT JOIN ryn_runs r ON r.chat=chats.id
            LEFT JOIN archived_chats a ON a.chat=chats.id
            LEFT JOIN chat_titles n ON n.chat=chats.id
            WHERE id != 'orchestrator' ORDER BY updated_at DESC, chats.rowid DESC",
            &[],
        )?;
        Ok(rows
            .into_iter()
            .map(|row| Summary {
                id: row[0].clone(),
                folder: row[1].clone(),
                profile: row[2].clone(),
                title: one_line(&row[3]),
                updated: row[4].clone(),
                managed: row[5] == "1",
                archived: row[11] == "1",
                agent_id: row[12].clone(),
                native_id: row[6].clone(),
                terminal: (!row[7].is_empty()).then(|| TerminalProfile {
                    agent: row[7].clone(),
                    kind: row[8].clone(),
                    model: row[9].clone(),
                    effort: row[10].clone(),
                }),
            })
            .collect())
    }

    pub fn read(&self, id: &str) -> Result<Vec<Message>, String> {
        self.0
            .query(
                "SELECT position,role,body FROM messages WHERE chat_id=? ORDER BY position",
                &[id],
            )?
            .into_iter()
            .map(|row| {
                Ok(Message {
                    position: row[0].parse().map_err(|_| "Invalid message position")?,
                    role: row[1].clone(),
                    text: row[2].clone(),
                })
            })
            .collect()
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.0.query("DELETE FROM chats WHERE id=?", &[id])?;
        self.0.query("DELETE FROM chat_order WHERE chat=?", &[id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_chains_are_kept_per_message_and_go_with_the_chat() {
        let root = tempfile::tempdir().unwrap();
        let db = History::open(root.path()).unwrap();
        let chat = Chat {
            id: "chat".into(),
            folder: "/project".into(),
            profile: "Native".into(),
            native_id: String::new(),
        };
        let message = |position, role: &str| Message {
            position,
            role: role.into(),
            text: "text".into(),
        };
        db.store(
            &chat,
            &[
                message(1, "user"),
                message(2, "assistant"),
                message(4, "assistant"),
            ],
        )
        .unwrap();
        assert!(db.save_thinking("chat", 3, "{}").is_err());
        db.save_thinking("chat", 2, "first").unwrap();
        db.save_thinking("chat", 2, "second").unwrap();
        db.save_thinking("chat", 4, "later").unwrap();
        let chains = db.thinking("chat", 1).unwrap();
        assert_eq!(chains.len(), 2);
        assert_eq!(chains[&2], "second");
        assert_eq!(db.thinking("chat", 3).unwrap().len(), 1);
        db.0.query("DELETE FROM chats WHERE id='chat'", &[])
            .unwrap();
        assert!(db.thinking("chat", 1).unwrap().is_empty());
    }

    #[test]
    fn moving_a_folder_moves_its_chats_and_restarts_their_sessions() {
        let root = tempfile::tempdir().unwrap();
        let db = History::open(root.path()).unwrap();
        let message = [Message {
            position: 1,
            role: "user".into(),
            text: "hello".into(),
        }];
        for (id, folder) in [("moved", "/trees/old"), ("stays", "/project")] {
            let chat = Chat {
                id: id.into(),
                folder: folder.into(),
                profile: "Claude".into(),
                native_id: String::new(),
            };
            db.store(&chat, &message).unwrap();
        }
        db.0.query(
            "INSERT INTO ryn_runs(chat,agent,model,remote,delegated,state) VALUES('moved','claude','','session',0,'Completed')",
            &[],
        )
        .unwrap();
        db.set_order("/trees/old", &["moved".into()]).unwrap();

        assert_eq!(db.move_folder("/trees/old", "/trees/new").unwrap(), 1);
        let folders: Vec<_> = db
            .list()
            .unwrap()
            .into_iter()
            .map(|s| (s.id, s.folder))
            .collect();
        assert!(folders.contains(&("moved".into(), "/trees/new".into())));
        assert!(folders.contains(&("stays".into(), "/project".into())));
        let remote =
            db.0.query("SELECT remote FROM ryn_runs WHERE chat='moved'", &[])
                .unwrap();
        assert_eq!(remote[0][0], "");
        let order =
            db.0.query("SELECT project FROM chat_order WHERE chat='moved'", &[])
                .unwrap();
        assert_eq!(order[0][0], "/trees/new");
        assert_eq!(db.move_folder("/nowhere", "/else").unwrap(), 0);
    }

    #[test]
    fn only_explicit_archives_survive_restarts_as_archived() {
        let root = tempfile::tempdir().unwrap();
        let open = || History::open(root.path()).unwrap();
        let chat = Chat {
            id: "existing".into(),
            folder: "/project".into(),
            profile: "Claude".into(),
            native_id: "session".into(),
        };
        let messages = [Message {
            position: 1,
            role: "user".into(),
            text: "hello".into(),
        }];
        let db = open();
        db.store(&chat, &messages).unwrap();
        db.0.query("DROP TABLE archived_chats", &[]).unwrap();
        drop(db);

        assert!(!open().list().unwrap()[0].archived);
        open().set_archived(&chat.id, true).unwrap();
        open().store(&chat, &messages).unwrap();
        assert!(open().list().unwrap()[0].archived);
        open().set_archived(&chat.id, false).unwrap();
        assert!(!open().list().unwrap()[0].archived);
        assert_eq!(open().read(&chat.id).unwrap(), messages);
        open().set_archived(&chat.id, true).unwrap();
        open().delete(&chat.id).unwrap();
        open().store(&chat, &messages).unwrap();
        assert!(!open().list().unwrap()[0].archived);
    }

    #[test]
    fn sidebar_order_and_subjects_survive_restarts() {
        let root = tempfile::tempdir().unwrap();
        let open = || History::open(root.path()).unwrap();
        let db = open();
        assert!(db.order().unwrap().is_empty());
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        db.set_order("/one", &ids(&["new", "b", "a"])).unwrap();
        db.set_order("/two", &ids(&["c"])).unwrap();
        db.set_order("/one", &ids(&["a", "new"])).unwrap();
        drop(db);
        let order = open().order().unwrap();
        assert_eq!(order[std::path::Path::new("/one")], ["a", "new"]);
        assert_eq!(order[std::path::Path::new("/two")], ["c"]);

        let chat = Chat {
            id: "a".into(),
            folder: "/one".into(),
            profile: "Claude".into(),
            native_id: String::new(),
        };
        assert_eq!(open().subject("a").unwrap(), None);
        let text = |position, text: &str| Message {
            position,
            role: "user".into(),
            text: text.into(),
        };
        open()
            .store(&chat, &[text(2, "later"), text(1, "  Fix the\n navbar  ")])
            .unwrap();
        assert_eq!(
            open().subject("a").unwrap().as_deref(),
            Some("Fix the navbar")
        );
        assert_eq!(open().list().unwrap()[0].title, "Fix the navbar");
        open().delete("a").unwrap();
        assert_eq!(
            open().order().unwrap()[std::path::Path::new("/one")],
            ["new"]
        );
    }

    #[test]
    fn rejected_batch_leaves_no_partial_chat() {
        let root = tempfile::tempdir().unwrap();
        let history = History::open(root.path()).unwrap();
        let chat = Chat {
            id: "id".into(),
            folder: "project".into(),
            profile: "Claude".into(),
            native_id: "session".into(),
        };
        let messages = [
            Message {
                position: 1,
                role: "user".into(),
                text: "hello".into(),
            },
            Message {
                position: 2,
                role: "tool".into(),
                text: "hidden".into(),
            },
        ];
        assert!(history.store(&chat, &messages).is_err());
        assert!(history.list().unwrap().is_empty());
        assert!(history.read(&chat.id).unwrap().is_empty());
        history.store(&chat, &messages[..1]).unwrap();
        assert_eq!(history.read(&chat.id).unwrap(), messages[..1]);
    }
}

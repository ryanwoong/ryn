//! Earlier versions of a conversation, kept when you edit a message you sent.
//!
//! `messages` always holds the version on screen, so the rest of ryn reads
//! one straight conversation. Editing the message at a position saves it and
//! everything after it as a version of that position: the replies, their
//! steps and summaries, versions of later messages and the agent session
//! that held them. The edited message then takes its place. Showing another
//! version swaps the tail on screen for the saved one in the same way.
use crate::{history::History, sqlite::Connection, workspace::Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub fn install(db: &Connection) -> Result<()> {
    // `tail` is empty for the version on screen.
    db.query(
        "CREATE TABLE IF NOT EXISTS message_versions (
            chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
            position INTEGER NOT NULL, version INTEGER NOT NULL, tail TEXT NOT NULL,
            PRIMARY KEY(chat_id, position, version)
        ) WITHOUT ROWID",
        &[],
    )?;
    Ok(())
}

/// Which version of a message is shown, counting from 1, and how many there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    pub shown: usize,
    pub count: usize,
}

/// A conversation from one message on, as saved for a version not on screen.
#[derive(Default, Serialize, Deserialize)]
struct Tail {
    /// Position, role and text.
    messages: Vec<(i64, String, String)>,
    /// Position and thinking chain.
    thinking: Vec<(i64, String)>,
    /// Versions of later messages: position, version and tail.
    versions: Vec<(i64, i64, String)>,
    summaries: Vec<Summary>,
    /// The agent session that this version continued, if any.
    session: Option<Session>,
}

#[derive(Serialize, Deserialize)]
struct Summary {
    scope: String,
    body: String,
    pinned: bool,
    enabled: bool,
    boundary: i64,
}

#[derive(Serialize, Deserialize)]
struct Session {
    agent: String,
    model: String,
    remote: String,
}

fn number(text: &str) -> Result<i64> {
    text.parse().map_err(|_| "Invalid message position".into())
}

impl History {
    /// The versions of each message that has more than one.
    pub fn versions(&self, chat: &str) -> Result<HashMap<i64, Versions>> {
        let mut out = HashMap::new();
        for row in self.0.query(
            "SELECT position, count(*), 1 + count(CASE WHEN version <
                 (SELECT version FROM message_versions s WHERE s.chat_id=v.chat_id
                  AND s.position=v.position AND s.tail='') THEN 1 END)
             FROM message_versions v WHERE chat_id=? GROUP BY position",
            &[chat],
        )? {
            let count = number(&row[1])? as usize;
            if count > 1 {
                let shown = number(&row[2])? as usize;
                out.insert(number(&row[0])?, Versions { shown, count });
            }
        }
        Ok(out)
    }

    /// Saves the conversation from your message at `position` on as a version,
    /// then puts `text` in its place as the newest version. The next turn
    /// starts a new agent session, as the old one holds the replaced tail.
    pub fn edit(&self, chat: &str, position: i64, text: &str) -> Result<()> {
        let at = position.to_string();
        self.transaction(|| {
            let role = self.0.query(
                "SELECT role FROM messages WHERE chat_id=? AND position=?",
                &[chat, &at],
            )?;
            if role.first().map(|row| row[0].as_str()) != Some("user") {
                return Err("That message is no longer in this chat.".into());
            }
            let old =
                serde_json::to_string(&self.take(chat, position)?).map_err(|e| e.to_string())?;
            let shown = self.0.query(
                "UPDATE message_versions SET tail=?3 WHERE chat_id=?1 AND position=?2 AND tail=''
                 RETURNING version",
                &[chat, &at, &old],
            )?;
            if shown.is_empty() {
                self.0.query(
                    "INSERT INTO message_versions(chat_id,position,version,tail)
                     VALUES(?1,?2,coalesce((SELECT max(version) FROM message_versions
                       WHERE chat_id=?1 AND position=?2),0)+1,?3)",
                    &[chat, &at, &old],
                )?;
            }
            self.0.query(
                "INSERT INTO message_versions(chat_id,position,version,tail)
                 SELECT ?1, ?2, max(version)+1, '' FROM message_versions
                 WHERE chat_id=?1 AND position=?2",
                &[chat, &at],
            )?;
            self.0.query(
                "INSERT INTO messages(chat_id,position,role,body) VALUES(?,?,'user',?)",
                &[chat, &at, text],
            )?;
            self.0
                .query("UPDATE ryn_runs SET remote='' WHERE chat=?", &[chat])?;
            self.0.query(
                "UPDATE chats SET updated_at=unixepoch() WHERE id=?",
                &[chat],
            )?;
            // New replies save their own steps. Steps looked up later in the
            // new session's files would no longer line up with positions.
            self.0.query(
                "INSERT INTO trace_imports(chat) VALUES(?) ON CONFLICT DO NOTHING",
                &[chat],
            )?;
            Ok(())
        })
    }

    /// Shows version `shown` (counting from 1) of the message at `position`,
    /// saving the version on screen in its place.
    pub fn show_version(&self, chat: &str, position: i64, shown: usize) -> Result<()> {
        let at = position.to_string();
        self.transaction(|| {
            let rows = self.0.query(
                "SELECT version, tail FROM message_versions WHERE chat_id=? AND position=?
                 ORDER BY version",
                &[chat, &at],
            )?;
            let Some(target) = shown.checked_sub(1).and_then(|i| rows.get(i)) else {
                return Err("That version is no longer saved.".into());
            };
            if target[1].is_empty() {
                return Ok(());
            }
            let tail: Tail = serde_json::from_str(&target[1]).map_err(|e| e.to_string())?;
            let current =
                serde_json::to_string(&self.take(chat, position)?).map_err(|e| e.to_string())?;
            self.0.query(
                "UPDATE message_versions SET tail=?3 WHERE chat_id=?1 AND position=?2 AND tail=''",
                &[chat, &at, &current],
            )?;
            self.0.query(
                "UPDATE message_versions SET tail='' WHERE chat_id=? AND position=? AND version=?",
                &[chat, &at, &target[0]],
            )?;
            self.put(chat, &tail)
        })
    }

    /// Removes the conversation from `position` on and returns it.
    fn take(&self, chat: &str, position: i64) -> Result<Tail> {
        let at = position.to_string();
        let db = &self.0;
        let mut tail = Tail::default();
        for row in db.query(
            "SELECT position, role, body FROM messages WHERE chat_id=? AND position>=?
             ORDER BY position",
            &[chat, &at],
        )? {
            tail.messages
                .push((number(&row[0])?, row[1].clone(), row[2].clone()));
        }
        for row in db.query(
            "SELECT position, chain FROM message_thinking WHERE chat_id=? AND position>=?
             ORDER BY position",
            &[chat, &at],
        )? {
            tail.thinking.push((number(&row[0])?, row[1].clone()));
        }
        for row in db.query(
            "SELECT position, version, tail FROM message_versions WHERE chat_id=? AND position>?
             ORDER BY position, version",
            &[chat, &at],
        )? {
            tail.versions
                .push((number(&row[0])?, number(&row[1])?, row[2].clone()));
        }
        for row in db.query(
            "SELECT scope, body, pinned, enabled, boundary FROM notes
             WHERE source=? AND origin='Summary' AND boundary>=? ORDER BY boundary",
            &[chat, &at],
        )? {
            tail.summaries.push(Summary {
                scope: row[0].clone(),
                body: row[1].clone(),
                pinned: row[2] == "1",
                enabled: row[3] == "1",
                boundary: number(&row[4])?,
            });
        }
        tail.session = db
            .query(
                "SELECT agent, model, remote FROM ryn_runs WHERE chat=?",
                &[chat],
            )?
            .pop()
            .map(|row| Session {
                agent: row[0].clone(),
                model: row[1].clone(),
                remote: row[2].clone(),
            });
        db.query(
            "DELETE FROM messages WHERE chat_id=? AND position>=?",
            &[chat, &at],
        )?;
        db.query(
            "DELETE FROM message_versions WHERE chat_id=? AND position>?",
            &[chat, &at],
        )?;
        db.query(
            "DELETE FROM notes WHERE source=? AND origin='Summary' AND boundary>=?",
            &[chat, &at],
        )?;
        Ok(tail)
    }

    /// Puts a saved conversation back on screen after the messages before it.
    fn put(&self, chat: &str, tail: &Tail) -> Result<()> {
        let db = &self.0;
        for (position, role, body) in &tail.messages {
            db.query(
                "INSERT INTO messages(chat_id,position,role,body) VALUES(?,?,?,?)",
                &[chat, &position.to_string(), role, body],
            )?;
        }
        for (position, chain) in &tail.thinking {
            self.save_thinking(chat, *position, chain)?;
        }
        for (position, version, saved) in &tail.versions {
            db.query(
                "INSERT INTO message_versions(chat_id,position,version,tail) VALUES(?,?,?,?)",
                &[chat, &position.to_string(), &version.to_string(), saved],
            )?;
        }
        for s in &tail.summaries {
            db.query(
                "INSERT OR IGNORE INTO notes(scope,body,pinned,enabled,source,origin,boundary)
                 VALUES(?,?,?,?,?,'Summary',?)",
                &[
                    &s.scope,
                    &s.body,
                    if s.pinned { "1" } else { "0" },
                    if s.enabled { "1" } else { "0" },
                    chat,
                    &s.boundary.to_string(),
                ],
            )?;
        }
        // Continue that version's agent session if the chat still uses the
        // same profile and model; otherwise the next turn starts a new one.
        let (agent, model, remote) = tail
            .session
            .as_ref()
            .map_or(("", "", ""), |s| (&s.agent, &s.model, &s.remote));
        db.query(
            "UPDATE ryn_runs SET remote=CASE WHEN agent=?1 AND model=?2 THEN ?3 ELSE '' END
             WHERE chat=?4",
            &[agent, model, remote, chat],
        )?;
        db.query(
            "UPDATE chats SET updated_at=unixepoch(),
             provider_session_id=coalesce((SELECT remote FROM ryn_runs WHERE chat=?1 AND remote!=''),
               provider_session_id)
             WHERE id=?1",
            &[chat],
        )?;
        Ok(())
    }

    fn transaction<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.0.query("BEGIN IMMEDIATE", &[])?;
        let result = work();
        let result = result.and_then(|value| self.0.query("COMMIT", &[]).map(|_| value));
        if result.is_err() {
            let _ = self.0.query("ROLLBACK", &[]);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Chat, Message};

    fn texts(db: &History) -> Vec<String> {
        db.read("c").unwrap().into_iter().map(|m| m.text).collect()
    }

    fn setup() -> (tempfile::TempDir, History) {
        let root = tempfile::tempdir().unwrap();
        let db = History::open(root.path()).unwrap();
        let chat = Chat {
            id: "c".into(),
            folder: "/project".into(),
            profile: "Claude".into(),
            native_id: "first-session".into(),
        };
        let say = |position, role: &str, text: &str| Message {
            position,
            role: role.into(),
            text: text.into(),
        };
        db.store(
            &chat,
            &[
                say(1, "user", "A"),
                say(2, "assistant", "reply to A"),
                say(3, "user", "B"),
                say(4, "assistant", "reply to B"),
            ],
        )
        .unwrap();
        db.save_thinking("c", 4, "steps for B").unwrap();
        db.0.query(
            "INSERT INTO ryn_runs(chat,agent,model,remote,delegated,state)
             VALUES('c','claude','opus','first-session',0,'Completed')",
            &[],
        )
        .unwrap();
        db.0.query(
            "INSERT INTO notes(scope,body,source,origin,boundary) VALUES('/project','old summary','c','Summary',4)",
            &[],
        )
        .unwrap();
        (root, db)
    }

    fn remote(db: &History) -> String {
        db.binding("c").unwrap().unwrap().remote
    }

    #[test]
    fn editing_keeps_the_old_conversation_as_a_version() {
        let (_root, db) = setup();
        assert!(db.versions("c").unwrap().is_empty());
        assert!(db.edit("c", 2, "not mine").is_err());
        assert!(db.edit("c", 9, "gone").is_err());

        db.edit("c", 3, "B2").unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B2"]);
        assert!(db.thinking("c", 1).unwrap().is_empty());
        assert_eq!(remote(&db), "", "the next turn starts a new session");
        let summaries =
            db.0.query("SELECT body FROM notes WHERE source='c'", &[])
                .unwrap();
        assert!(summaries.is_empty());
        assert_eq!(
            db.versions("c").unwrap()[&3],
            Versions { shown: 2, count: 2 }
        );

        // The new version's reply and session, then back to the first.
        db.store(
            &Chat {
                id: "c".into(),
                folder: "/project".into(),
                profile: "Claude".into(),
                native_id: String::new(),
            },
            &[Message {
                position: 4,
                role: "assistant".into(),
                text: "reply to B2".into(),
            }],
        )
        .unwrap();
        db.0.query("UPDATE ryn_runs SET remote='second-session'", &[])
            .unwrap();
        db.show_version("c", 3, 1).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B", "reply to B"]);
        assert_eq!(db.thinking("c", 1).unwrap()[&4], "steps for B");
        assert_eq!(remote(&db), "first-session");
        let summaries =
            db.0.query("SELECT body, boundary FROM notes WHERE source='c'", &[])
                .unwrap();
        assert_eq!(summaries, [["old summary", "4"]]);
        assert_eq!(
            db.versions("c").unwrap()[&3],
            Versions { shown: 1, count: 2 }
        );

        db.show_version("c", 3, 2).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B2", "reply to B2"]);
        assert_eq!(remote(&db), "second-session");
        assert!(db.show_version("c", 3, 3).is_err());
        assert!(db.show_version("c", 3, 0).is_err());
        // Showing the version already on screen changes nothing.
        db.show_version("c", 3, 2).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B2", "reply to B2"]);
    }

    #[test]
    fn versions_of_later_messages_go_with_their_version() {
        let (_root, db) = setup();
        db.edit("c", 3, "B2").unwrap();
        db.edit("c", 1, "A2").unwrap();
        assert_eq!(texts(&db), ["A2"]);
        assert_eq!(
            db.versions("c").unwrap().into_iter().collect::<Vec<_>>(),
            [(1, Versions { shown: 2, count: 2 })]
        );
        db.edit("c", 1, "A3").unwrap();
        assert_eq!(
            db.versions("c").unwrap()[&1],
            Versions { shown: 3, count: 3 }
        );

        db.show_version("c", 1, 1).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B2"]);
        let versions = db.versions("c").unwrap();
        assert_eq!(versions[&1], Versions { shown: 1, count: 3 });
        assert_eq!(versions[&3], Versions { shown: 2, count: 2 });
        db.show_version("c", 3, 1).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B", "reply to B"]);

        db.show_version("c", 1, 2).unwrap();
        assert_eq!(texts(&db), ["A2"]);
        db.show_version("c", 1, 1).unwrap();
        assert_eq!(texts(&db), ["A", "reply to A", "B", "reply to B"]);
        assert_eq!(db.versions("c").unwrap()[&3].shown, 1);

        // A session saved under another model isn't continued.
        db.show_version("c", 1, 3).unwrap();
        db.select_model("c", "claude", "sonnet", "", "").unwrap();
        db.show_version("c", 1, 1).unwrap();
        assert_eq!(remote(&db), "");

        db.delete("c").unwrap();
        assert!(db.versions("c").unwrap().is_empty());
    }
}

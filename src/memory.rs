use crate::{
    history::{History, Message},
    sqlite::Connection,
    workspace::{MAIN, Result},
};
use serde_json::{Value, json};

pub fn install(db: &Connection) -> Result<()> {
    let has = |column: &str| {
        db.query(
            "SELECT 1 FROM pragma_table_info('ryn_runs') WHERE name=?",
            &[column],
        )
        .map(|rows| !rows.is_empty())
    };
    if has("mode")? {
        return Ok(());
    }
    db.query("BEGIN IMMEDIATE", &[])?;
    if !db.query("PRAGMA table_info(ryn_runs)", &[])?.is_empty() {
        for column in ["effort", "mode"] {
            if !has(column)? {
                db.query(
                    &format!("ALTER TABLE ryn_runs ADD COLUMN {column} TEXT"),
                    &[],
                )?;
            }
        }
    }
    for sql in [
        "CREATE TABLE IF NOT EXISTS ryn_runs(chat TEXT PRIMARY KEY REFERENCES chats(id) ON DELETE CASCADE, agent TEXT, model TEXT, remote TEXT, delegated INTEGER, state TEXT, effort TEXT, mode TEXT)",
        "CREATE TABLE IF NOT EXISTS notes(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, body TEXT NOT NULL, pinned INTEGER DEFAULT 0, enabled INTEGER DEFAULT 1, source TEXT, origin TEXT, boundary INTEGER, UNIQUE(source,boundary))",
        "CREATE INDEX IF NOT EXISTS notes_scope ON notes(scope,pinned)",
        "CREATE TABLE IF NOT EXISTS run_usage(chat TEXT REFERENCES chats(id) ON DELETE CASCADE, profile TEXT, model TEXT, tokens INTEGER, turns INTEGER, PRIMARY KEY(chat,profile,model))",
        "CREATE TRIGGER IF NOT EXISTS summary_delete AFTER DELETE ON chats BEGIN DELETE FROM notes WHERE source=old.id AND origin='Summary'; END",
        "COMMIT",
    ] {
        db.query(sql, &[])?;
    }
    Ok(())
}
pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
pub struct Binding {
    pub agent: String,
    pub model: String,
    pub effort: Option<String>,
    /// The chat's approval mode, once one was saved.
    pub mode: Option<String>,
    pub remote: String,
    pub delegated: bool,
    pub archived: bool,
    pub project: std::path::PathBuf,
}

impl History {
    pub fn recent(&self, id: &str, before: i64, limit: usize) -> Result<Vec<Message>> {
        let rows=self.0.query("SELECT position,role,body FROM messages WHERE chat_id=? AND position<? ORDER BY position DESC LIMIT ?",&[id,&before.to_string(),&limit.to_string()])?;
        Ok(rows
            .into_iter()
            .rev()
            .map(|r| Message {
                position: r[0].parse().unwrap_or_default(),
                role: r[1].clone(),
                text: r[2].clone(),
            })
            .collect())
    }
    /// Recent messages before `before`, newest first until `budget` runs out,
    /// returned oldest first.
    pub fn context(&self, id: &str, budget: usize, before: i64) -> Result<Vec<Value>> {
        let mut remaining = budget;
        let mut out = Vec::new();
        let rows=self.0.query(
            "SELECT role,substr(body,1,?2) FROM messages WHERE chat_id=?1 AND position<?3 ORDER BY position DESC LIMIT 64",
            &[id,&budget.to_string(),&before.to_string()])?;
        for row in rows {
            let text = clip(&row[1], remaining);
            remaining = remaining.saturating_sub(text.chars().count() + 16);
            out.push(json!({"role":row[0],"content":text}));
            if remaining == 0 {
                break;
            }
        }
        out.reverse();
        Ok(out)
    }
    pub fn summarize(&self, id: &str, scope: &str, end: i64) -> Result<()> {
        if end < 12 || end % 12 != 0 {
            return Ok(());
        }
        let rows=self.0.query("SELECT role, substr(body,1,160) FROM messages WHERE chat_id=? AND position<=? ORDER BY position DESC LIMIT 12",&[id,&end.to_string()])?;
        let body = rows
            .iter()
            .rev()
            .map(|r| format!("{} · {}", r[0], r[1]))
            .collect::<Vec<_>>()
            .join("\n");
        self.0.query("INSERT OR IGNORE INTO notes(scope,body,source,origin,boundary) VALUES(?,?,?,'Summary',?)",&[scope,&body,id,&end.to_string()])?;
        Ok(())
    }
    pub fn recall(&self, scope: &str, id: &str, query: &str, budget: usize) -> Result<String> {
        if budget == 0 {
            return Ok(String::new());
        }
        let rows=self.0.query("SELECT pinned,origin,substr(body,1,?3) FROM notes WHERE enabled AND (scope='' OR scope=?1) AND (origin!='Summary' OR source=?2) ORDER BY pinned DESC,id DESC LIMIT 100",&[scope,id,&budget.to_string()])?;
        let words = query
            .split_whitespace()
            .filter(|s| s.len() > 2)
            .take(20)
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mut ranked = rows
            .into_iter()
            .map(|row| {
                let lower = row[2].to_lowercase();
                let n = words.iter().filter(|w| lower.contains(w.as_str())).count();
                (row[0] == "1", n, format!("{} · {}", row[1], row[2]))
            })
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(p, n, _)| std::cmp::Reverse((*p, *n)));
        Ok(clip(
            &ranked
                .into_iter()
                .take(12)
                .map(|(_, _, s)| s)
                .collect::<Vec<_>>()
                .join("\n"),
            budget,
        ))
    }
    pub fn search(&self, id: &str, query: &str) -> Result<Value> {
        let terms = query
            .split_whitespace()
            .take(10)
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        if terms.is_empty() {
            return Err("Enter search terms.".into());
        }
        let db = &self.0;
        db.query("BEGIN IMMEDIATE", &[])?;
        let build = || {
            db.query(
                "CREATE TABLE IF NOT EXISTS indexed_messages(
                id INTEGER PRIMARY KEY,chat TEXT, pos INTEGER, UNIQUE(chat,pos),
                FOREIGN KEY(chat,pos) REFERENCES messages(chat_id,position) ON DELETE CASCADE)",
                &[],
            )?;
            db.query(
                "CREATE VIRTUAL TABLE IF NOT EXISTS transcript USING fts5(body)",
                &[],
            )?;
            db.query(
                "CREATE TRIGGER IF NOT EXISTS indexed_delete AFTER DELETE ON indexed_messages
                BEGIN DELETE FROM transcript WHERE rowid=old.id; END",
                &[],
            )?;
            db.query(
                "CREATE TRIGGER IF NOT EXISTS indexed_insert AFTER INSERT ON indexed_messages
                BEGIN INSERT INTO transcript(rowid,body) SELECT new.id,body FROM messages
                WHERE chat_id=new.chat AND position=new.pos; END",
                &[],
            )?;
            db.query(
                "CREATE TRIGGER IF NOT EXISTS indexed_edit AFTER UPDATE OF body ON messages
                WHEN new.body!=old.body BEGIN DELETE FROM indexed_messages
                WHERE chat=old.chat_id AND pos=old.position; END",
                &[],
            )?;
            db.query(
                "INSERT OR IGNORE INTO indexed_messages(chat,pos)
                SELECT chat_id,position FROM messages WHERE chat_id=?",
                &[id],
            )?;
            db.query("COMMIT", &[])?;
            Ok::<_, String>(())
        };
        if let Err(error) = build() {
            let _ = db.query("ROLLBACK", &[]);
            if error.contains("no such module: fts5") {
                return Ok(json!(db.query("SELECT position,role,substr(body,1,700) FROM messages
                    WHERE chat_id=? AND instr(lower(body),lower(?)) ORDER BY position DESC LIMIT 10",&[id,query])?));
            }
            return Err(error);
        }
        let rows = db.query(
            "SELECT pos,role,substr(snippet(transcript,0,'','','…',60),1,1200)
            FROM transcript JOIN indexed_messages i ON transcript.rowid=i.id
            JOIN messages m ON m.chat_id=i.chat AND m.position=i.pos
            WHERE transcript MATCH ? AND i.chat=? ORDER BY rank LIMIT 10",
            &[&terms, id],
        )?;
        Ok(json!(rows))
    }
    pub fn add_note(&self, scope: &str, body: &str, source: &str, origin: &str) -> Result<()> {
        if body.trim().is_empty() || body.len() > 16000 {
            return Err("Enter 1–16000 bytes of memory.".into());
        }
        self.0.query(
            "INSERT INTO notes(scope,body,source,origin) VALUES(?,?,?,?)",
            &[scope, body, source, origin],
        )?;
        Ok(())
    }
    pub fn binding(&self, id: &str) -> Result<Option<Binding>> {
        let rows = self.0.query(
            "SELECT agent, model, effort, effort IS NOT NULL, remote, delegated, project_path,
             EXISTS(SELECT 1 FROM archived_chats WHERE chat=chats.id), mode, mode IS NOT NULL
             FROM ryn_runs JOIN chats ON chat=id WHERE chat=?",
            &[id],
        )?;
        Ok(rows.first().map(|row| Binding {
            agent: row[0].clone(),
            model: row[1].clone(),
            effort: (row[3] == "1").then(|| row[2].clone()),
            remote: row[4].clone(),
            delegated: row[5] == "1",
            project: (&row[6]).into(),
            archived: row[7] == "1",
            mode: (row[9] == "1").then(|| row[8].clone()),
        }))
    }

    /// Saves a chat's profile, model, effort and approval mode. A new profile
    /// or model starts a new CLI session; a new effort or mode keeps it.
    pub fn select_model(
        &self,
        chat: &str,
        agent: &str,
        model: &str,
        effort: &str,
        mode: &str,
    ) -> Result<()> {
        self.0.query(
            "UPDATE ryn_runs SET agent=?1, model=?2, effort=?3, mode=?5,
             remote=CASE WHEN agent=?1 AND model=?2 THEN remote ELSE '' END WHERE chat=?4",
            &[agent, model, effort, chat, mode],
        )?;
        Ok(())
    }

    pub fn select_mode(&self, chat: &str, mode: &str) -> Result<()> {
        self.0
            .query("UPDATE ryn_runs SET mode=? WHERE chat=?", &[mode, chat])?;
        Ok(())
    }

    pub fn tasks(&self) -> Result<Vec<Vec<String>>> {
        self.0.query("SELECT chat,project_path,profile,state,coalesce((SELECT title FROM chat_titles WHERE chat=chats.id), substr((SELECT body FROM messages WHERE chat_id=chat ORDER BY position LIMIT 1),1,140)) FROM ryn_runs JOIN chats ON chat=id WHERE delegated=1 AND chat!=? AND chat NOT IN (SELECT chat FROM archived_chats) ORDER BY updated_at DESC LIMIT 40",&[MAIN])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Chat;
    #[test]
    fn existing_runs_keep_their_session_until_the_profile_or_model_changes() {
        let temp = tempfile::tempdir().unwrap();
        let db = History::open(temp.path()).unwrap();
        db.0.query("DROP TABLE ryn_runs", &[]).unwrap();
        db.0.query("CREATE TABLE ryn_runs(chat TEXT PRIMARY KEY, agent TEXT, model TEXT, remote TEXT, delegated INTEGER, state TEXT)", &[]).unwrap();
        db.0.query("INSERT INTO chats(id,project_path,profile,provider_session_id) VALUES('c','/tmp','p','session')", &[]).unwrap();
        db.0.query(
            "INSERT INTO ryn_runs VALUES('c','p','a','session',1,'Completed')",
            &[],
        )
        .unwrap();
        drop(db);
        let db = History::open(temp.path()).unwrap();
        let binding = || db.binding("c").unwrap().unwrap();
        assert_eq!(binding().effort, None);
        assert_eq!(binding().mode, None);
        db.select_model("c", "p", "a", "high", "plan").unwrap();
        assert_eq!(binding().remote, "session");
        assert_eq!(binding().effort.as_deref(), Some("high"));
        assert_eq!(binding().mode.as_deref(), Some("plan"));
        db.select_mode("c", "acceptEdits").unwrap();
        assert_eq!(binding().remote, "session");
        assert_eq!(binding().mode.as_deref(), Some("acceptEdits"));
        db.select_model("c", "p", "b", "", "").unwrap();
        assert_eq!(binding().remote, "");
        assert_eq!(binding().effort.as_deref(), Some(""));
        assert!(binding().delegated);
    }
    #[test]
    fn context_and_index_respect_scope_edits_and_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let db = History::open(temp.path()).unwrap();
        let chat = Chat {
            id: "id".into(),
            folder: "a".into(),
            profile: "test".into(),
            native_id: "".into(),
        };
        let messages = (1..=90)
            .map(|position| Message {
                position,
                role: "user".into(),
                text: format!("hello {position} abcdefghijklmnopqrstuvwxyz"),
            })
            .collect::<Vec<_>>();
        db.store(&chat, &messages).unwrap();
        assert_eq!(db.recent("id", 51, 20).unwrap()[0].position, 31);
        let short = db.context("id", 80, i64::MAX).unwrap();
        assert!(
            short.len() < 4
                && short.last().unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .contains("90")
        );
        assert_eq!(
            db.search("id", "hello").unwrap().as_array().unwrap().len(),
            10
        );
        db.store(
            &chat,
            &[Message {
                position: 1,
                role: "user".into(),
                text: "quokka".into(),
            }],
        )
        .unwrap();
        assert_eq!(
            db.search("id", "quokka").unwrap().as_array().unwrap().len(),
            1
        );
        db.summarize("id", "a", 12).unwrap();
        db.add_note("b", "secret", "id", "Agent").unwrap();
        db.add_note("", "shared", "", "User").unwrap();
        let notes = db.recall("a", "id", "quokka", 2000).unwrap();
        assert!(notes.contains("quokka") && notes.contains("shared") && !notes.contains("secret"));
        assert!(!db.recall("a", "other", "", 500).unwrap().contains("quokka"));
        db.delete("id").unwrap();
        assert_eq!(db.search("id", "hello").unwrap(), json!([]));
        assert!(!db.recall("a", "id", "", 500).unwrap().contains("quokka"));
    }
}

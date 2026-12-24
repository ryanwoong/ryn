//! The steps behind a reply: what the model thought and which tools it used.
//!
//! A tool step names the tool and its main input, such as the file it read
//! or the command it ran. Tool results are never kept, because file contents
//! and command output can hold secrets and ryn.db is plain text.
//!
//! Steps come from the live turn, or from the session files Claude Code and
//! Codex keep themselves, which also lets older chats get their steps back.
use crate::history::History;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "lowercase")]
pub enum Step {
    Thinking(String),
    Tool(String),
}

/// What is saved with a reply: its steps and how long it thought.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Record {
    /// Adds reasoning text; true when it starts a new step.
    pub fn think(&mut self, delta: &str) -> bool {
        if let Some(Step::Thinking(text)) = self.steps.last_mut() {
            text.push_str(delta);
            return false;
        }
        if delta.trim().is_empty() {
            return false;
        }
        self.steps
            .push(Step::Thinking(delta.trim_start().to_owned()));
        true
    }

    pub fn tool(&mut self, text: &str) {
        self.steps.push(Step::Tool(text.trim().to_owned()));
    }

    /// Adds a finished step; reasoning right after reasoning joins it.
    pub fn push(&mut self, step: Step) {
        if let Step::Thinking(more) = &step
            && let Some(Step::Thinking(text)) = self.steps.last_mut()
        {
            text.push_str("\n\n");
            text.push_str(more);
            return;
        }
        self.steps.push(step);
    }

    /// The header once thinking is done, such as "Thought for 12s · 3 steps".
    pub fn summary(&self) -> String {
        let thought = self.steps.iter().any(|s| matches!(s, Step::Thinking(_)));
        let tools = self
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Tool(_)))
            .count();
        let verb = if thought { "Thought" } else { "Worked" };
        let mut text = match self.seconds {
            Some(0) | None => format!("{verb} briefly"),
            Some(s) if s < 60 => format!("{verb} for {s}s"),
            Some(s) => format!("{verb} for {}m {}s", s / 60, s % 60),
        };
        match tools {
            0 => {}
            1 => text.push_str(" · 1 step"),
            n => text.push_str(&format!(" · {n} steps")),
        }
        text
    }
}

/// The longest step line kept.
const LINE: usize = 160;

/// One line, at most [`LINE`] characters, marking anything cut.
fn clip(text: &str) -> String {
    let mut lines = text.trim().lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let more = lines.next().is_some();
    let mut line = first.chars().take(LINE).collect::<String>();
    if more || first.chars().count() > LINE {
        line.push_str(" …");
    }
    line
}

/// `path` relative to the project folder when it is inside it.
fn relative(path: &str, folder: &Path) -> String {
    if folder.as_os_str().is_empty() {
        return path.into();
    }
    match Path::new(path).strip_prefix(folder) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".into(),
        Ok(rest) => rest.to_string_lossy().into_owned(),
        Err(_) => path.into(),
    }
}

/// The input keys that best say what a tool is working on, most telling first.
const TARGETS: [&str; 11] = [
    "path",
    "file_path",
    "query",
    "pattern",
    "url",
    "command",
    "chat",
    "project",
    "skill",
    "description",
    "name",
];

fn target(input: &Value, folder: &Path) -> Option<String> {
    TARGETS.iter().find_map(|key| {
        let text = input[*key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some(if key.ends_with("path") {
            relative(text, folder)
        } else {
            text.into()
        })
    })
}

/// The step line for a call to tool `name` with `input`, such as
/// "Reading src/main.rs" or "Running cargo test".
pub fn describe(name: &str, input: &Value, folder: &Path) -> String {
    let name = name.strip_prefix("mcp__ryn__").unwrap_or(name);
    // Other MCP tools are named mcp__<server>__<tool>.
    let short = name.rsplit("__").next().unwrap_or(name);
    let text = |key: &str| input[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let path = |key: &str| text(key).map(|p| relative(p, folder));
    let line = match name {
        "Bash" => text("command").map(|c| format!("Running {c}")),
        "Read" => path("file_path").map(|p| format!("Reading {p}")),
        "Write" => path("file_path").map(|p| format!("Writing {p}")),
        "Edit" | "MultiEdit" => path("file_path").map(|p| format!("Editing {p}")),
        "NotebookEdit" => path("notebook_path").map(|p| format!("Editing {p}")),
        "Glob" => text("pattern").map(|p| format!("Finding files matching {p}")),
        "Grep" => text("pattern").map(|p| match path("path") {
            Some(dir) => format!("Searching {dir} for {p}"),
            None => format!("Searching for {p}"),
        }),
        "WebFetch" => text("url").map(|u| format!("Fetching {u}")),
        "WebSearch" => text("query").map(|q| format!("Searching the web for {q}")),
        "Task" | "Agent" => text("description").map(|d| format!("Starting an agent · {d}")),
        "Skill" => text("skill").map(|s| format!("Using the {s} skill")),
        "TodoWrite" => Some("Updating the to-do list".into()),
        _ => None,
    };
    clip(&line.unwrap_or_else(|| match target(input, folder) {
        Some(target) => format!("Using {short} · {target}"),
        None => format!("Using {short}"),
    }))
}

/// The step line for a Codex item, or `None` when it is not a tool step.
pub fn codex_step(item: &Value, folder: &Path) -> Option<String> {
    let text = |key: &str| item[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let line = match item["type"].as_str()? {
        "commandExecution" => format!("Running {}", text("command")?),
        "mcpToolCall" | "dynamicToolCall" => {
            let tool = text("tool")?;
            match target(&item["arguments"], folder) {
                Some(target) => format!("Using {tool} · {target}"),
                None => format!("Using {tool}"),
            }
        }
        "fileChange" => {
            let paths = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| change["path"].as_str())
                .map(|p| relative(p, folder))
                .collect::<Vec<_>>();
            match paths.as_slice() {
                [] => "Editing files".into(),
                [one] => format!("Editing {one}"),
                [first, rest @ ..] => format!("Editing {first} and {} more", rest.len()),
            }
        }
        "webSearch" => match text("query") {
            Some(query) => format!("Searching for {query}"),
            None => "Searching the web".into(),
        },
        "imageView" => format!("Viewing {}", relative(text("path")?, folder)),
        _ => return None,
    };
    Some(clip(&line))
}

/// The reasoning a Codex item shares: its summary, or its raw text.
fn codex_thinking(item: &Value) -> Option<String> {
    ["summary", "content"].iter().find_map(|key| {
        let text = item[*key]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        (!text.is_empty()).then_some(text)
    })
}

/// The text parts of a message, or `None` when it has no text.
pub fn message_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.trim().is_empty()).then(|| text.replace('\0', "�"))
}

/// Seconds since the epoch of an ISO 8601 time.
fn seconds(time: &str) -> Option<f64> {
    let time = gtk::glib::DateTime::from_iso8601(time, None).ok()?;
    Some(time.to_unix() as f64 + f64::from(time.microsecond()) / 1e6)
}

/// One thing that happened in a session, in order.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// You sent a message, at this time.
    Prompt(Option<f64>),
    Step(Step),
    /// The agent wrote text, saved at `position`.
    Reply {
        position: i64,
        text: String,
        at: Option<f64>,
    },
}

/// The events in one record of a Claude Code session file, saved at `position`.
pub fn claude_events(item: &Value, position: i64, folder: &Path) -> Vec<Event> {
    let at = item["timestamp"].as_str().and_then(seconds);
    let content = &item["message"]["content"];
    match item["type"].as_str() {
        // A user record with only tool results is part of the turn, not a prompt.
        Some("user") if message_text(content).is_some() => vec![Event::Prompt(at)],
        Some("assistant") => {
            let mut events = Vec::new();
            let mut replied = false;
            for block in content.as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("thinking") => {
                        if let Some(text) = block["thinking"].as_str().map(str::trim)
                            && !text.is_empty()
                        {
                            events.push(Event::Step(Step::Thinking(text.into())));
                        }
                    }
                    Some("tool_use") => events.push(Event::Step(Step::Tool(describe(
                        block["name"].as_str().unwrap_or("a tool"),
                        &block["input"],
                        folder,
                    )))),
                    Some("text") if !replied => {
                        if let Some(text) = message_text(content) {
                            replied = true;
                            events.push(Event::Reply { position, text, at });
                        }
                    }
                    _ => {}
                }
            }
            events
        }
        _ => Vec::new(),
    }
}

/// The events in a Codex thread, from its `thread_items` rows: rollout
/// ordinal, item type, creation time in milliseconds and item JSON.
pub fn codex_events(rows: &[Vec<String>], folder: &Path) -> Vec<Event> {
    let mut events = Vec::new();
    for row in rows {
        let (Ok(position), Ok(item)) = (row[0].parse(), serde_json::from_str::<Value>(&row[3]))
        else {
            continue;
        };
        let at = row[2].parse::<f64>().ok().map(|ms| ms / 1000.);
        match row[1].as_str() {
            "userMessage" => events.push(Event::Prompt(at)),
            "agentMessage" => {
                if let Some(text) = message_text(&item["text"]) {
                    events.push(Event::Reply { position, text, at });
                }
            }
            "reasoning" => {
                if let Some(text) = codex_thinking(&item) {
                    events.push(Event::Step(Step::Thinking(text)));
                }
            }
            _ => {
                if let Some(line) = codex_step(&item, folder) {
                    events.push(Event::Step(Step::Tool(line)));
                }
            }
        }
    }
    events
}

/// The `thread_items` rows of Codex thread `id`, in order, without tool
/// output or diffs.
pub fn codex_rows(db: &crate::sqlite::Connection, id: &str) -> Result<Vec<Vec<String>>, String> {
    // Older Codex versions don't record when each item started.
    let timed = db
        .query("SELECT name FROM pragma_table_info('thread_items')", &[])?
        .iter()
        .any(|row| row[0] == "created_at_ms");
    let created = if timed { "created_at_ms" } else { "NULL" };
    db.query(
        &format!("SELECT rollout_ordinal, item_type, {created},
            CASE item_type
                WHEN 'commandExecution' THEN json_object('type', item_type, 'command', json_extract(item_json, '$.command'))
                WHEN 'mcpToolCall' THEN json_remove(item_json, '$.result')
                ELSE item_json END
         FROM thread_items WHERE thread_id=? ORDER BY rollout_ordinal"),
        &[id],
    )
}

fn elapsed(from: Option<f64>, to: Option<f64>) -> Option<u64> {
    let span = to? - from?;
    (span >= 0.).then(|| span.round() as u64)
}

/// Gathers the steps before each piece of text the agent wrote, as a
/// terminal transcript saves them: one message per piece of text.
#[derive(Default)]
pub struct Segments {
    record: Record,
    since: Option<f64>,
}

impl Segments {
    /// Takes the next event; returns a reply's position and steps once it is written.
    pub fn feed(&mut self, event: Event) -> Option<(i64, Record)> {
        match event {
            Event::Prompt(at) => {
                self.record = Record::default();
                self.since = at;
                None
            }
            Event::Step(step) => {
                self.record.push(step);
                None
            }
            Event::Reply { position, at, .. } => {
                let mut record = std::mem::take(&mut self.record);
                record.seconds = elapsed(self.since, at);
                self.since = at;
                (!record.steps.is_empty()).then_some((position, record))
            }
        }
    }
}

/// Each turn's last reply and all of the turn's steps, as a managed chat
/// saves them: one message for the whole turn.
fn turns(events: Vec<Event>) -> Vec<(String, Record)> {
    let mut turns = Vec::new();
    let mut record = Record::default();
    let (mut since, mut last) = (None, None::<(String, Option<f64>)>);
    let mut flush = |record: &mut Record, since, last: &mut Option<(String, Option<f64>)>| {
        let mut done = std::mem::take(record);
        if let Some((text, at)) = last.take() {
            done.seconds = elapsed(since, at);
            turns.push((text, done));
        }
    };
    for event in events {
        match event {
            Event::Prompt(at) => {
                flush(&mut record, since, &mut last);
                since = at;
            }
            Event::Step(step) => record.push(step),
            Event::Reply { text, at, .. } => last = Some((text, at)),
        }
    }
    flush(&mut record, since, &mut last);
    turns
}

fn same_reply(saved: &str, written: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (saved, written) = (words(saved), words(written));
    !written.is_empty() && (saved == written || saved.ends_with(&written))
}

/// Where Claude Code and Codex keep their sessions.
pub struct Sources {
    pub claude: PathBuf,
    pub codex: PathBuf,
}

impl Sources {
    /// The default folders, or `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.
    pub fn new() -> Self {
        let dir = |var: &str, default: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .unwrap_or_else(|| gtk::glib::home_dir().join(default))
        };
        Self {
            claude: dir("CLAUDE_CONFIG_DIR", ".claude").join("projects"),
            codex: dir("CODEX_HOME", ".codex"),
        }
    }

    /// The events of provider session `id`, if Claude Code or Codex has it.
    fn events(&self, id: &str, folder: &Path) -> Result<Option<Vec<Event>>, String> {
        if let Some(path) = crate::capture::claude_file(&self.claude, id)? {
            let (_, lines) = crate::capture::claude_lines(&path, None, 0)?;
            return Ok(Some(
                lines
                    .iter()
                    .flat_map(|(position, item)| claude_events(item, *position, folder))
                    .collect(),
            ));
        }
        let path = self.codex.join("thread_history_1.sqlite");
        if !path.is_file() {
            return Ok(None);
        }
        let rows = codex_rows(&crate::sqlite::Connection::open(&path, true)?, id)?;
        Ok((!rows.is_empty()).then(|| codex_events(&rows, folder)))
    }
}

/// Gives replies saved without steps the steps their provider session still
/// has, once per chat. Returns the chats that gained steps.
pub fn import(data: &Path, sources: &Sources) -> Result<Vec<String>, String> {
    let db = History::open(data)?;
    let chats = db.0.query(
        "SELECT id, project_path, provider_session_id, id IN (SELECT chat FROM ryn_runs)
         FROM chats WHERE provider_session_id != ''
         AND id NOT IN (SELECT chat FROM trace_imports)",
        &[],
    )?;
    let mut changed = Vec::new();
    for chat in chats {
        let [id, folder, session, managed] = &chat[..] else {
            continue;
        };
        match import_chat(&db, sources, id, Path::new(folder), session, managed == "1") {
            Ok(found) => {
                if found {
                    changed.push(id.clone());
                }
                db.0.query(
                    "INSERT INTO trace_imports(chat) VALUES(?) ON CONFLICT DO NOTHING",
                    &[id],
                )?;
            }
            // Try again next time, such as after a locked Codex database.
            Err(error) => eprintln!("Could not read steps for a saved chat ({error})"),
        }
    }
    Ok(changed)
}

/// The number of steps in a saved chain made only of bare tool names, such as
/// "Using Read", which ryn saved for Claude before it kept tool inputs.
/// Chains with reasoning are never replaced: Claude's session files often
/// leave it blank.
fn bare(chain: &str) -> Option<usize> {
    let record = serde_json::from_str::<Record>(chain).ok()?;
    let bare = !record.steps.is_empty()
        && record.steps.iter().all(|step| match step {
            Step::Tool(text) => text
                .strip_prefix("Using ")
                .is_some_and(|name| !name.contains(' ')),
            Step::Thinking(_) => false,
        });
    bare.then_some(record.steps.len())
}

fn import_chat(
    db: &History,
    sources: &Sources,
    id: &str,
    folder: &Path,
    session: &str,
    managed: bool,
) -> Result<bool, String> {
    let missing =
        db.0.query(
            "SELECT m.position, m.body, t.chain FROM messages m LEFT JOIN message_thinking t
             ON t.chat_id=m.chat_id AND t.position=m.position
             WHERE m.chat_id=? AND m.role='assistant' ORDER BY m.position",
            &[id],
        )?
        .into_iter()
        .filter(|row| row[2].is_empty() || bare(&row[2]).is_some())
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(false);
    }
    let Some(events) = sources.events(session, folder)? else {
        return Ok(false);
    };
    let mut found = false;
    let mut save = |position: &str, record: &Record| -> Result<(), String> {
        // Replace bare tool names only with at least as many named steps.
        let tools = record
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Tool(_)))
            .count();
        if let Some(row) = missing.iter().find(|row| row[0] == position)
            && bare(&row[2]).is_some_and(|saved| tools < saved)
        {
            return Ok(());
        }
        let json = serde_json::to_string(record).map_err(|e| e.to_string())?;
        found |= db.save_steps(id, position, &json)?;
        Ok(())
    };
    if managed {
        // A managed chat saves one reply per turn; find each in order.
        let turns = turns(events);
        let mut next = 0;
        for row in &missing {
            if let Some(offset) = turns[next..]
                .iter()
                .position(|(text, _)| same_reply(&row[1], text))
            {
                let (_, record) = &turns[next + offset];
                if !record.steps.is_empty() {
                    save(&row[0], record)?;
                }
                next += offset + 1;
            }
        }
    } else {
        // A terminal transcript saves each reply at its position in the session.
        let mut segments = Segments::default();
        for event in events {
            if let Some((position, record)) = segments.feed(event)
                && missing.iter().any(|row| row[0] == position.to_string())
            {
                save(&position.to_string(), &record)?;
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Chat, Message};
    use serde_json::json;
    use std::{fs, io::Write};

    #[test]
    fn tool_steps_name_their_input_on_one_line() {
        let folder = Path::new("/repo");
        let step = |name, input| describe(name, &input, folder);
        assert_eq!(
            step("Read", json!({"file_path":"/repo/src/main.rs"})),
            "Reading src/main.rs"
        );
        assert_eq!(
            step("Edit", json!({"file_path":"/elsewhere/a.rs"})),
            "Editing /elsewhere/a.rs"
        );
        assert_eq!(
            step(
                "Bash",
                json!({"command":"cargo test\ncargo fmt","description":"Run"})
            ),
            "Running cargo test …"
        );
        assert_eq!(
            step("Grep", json!({"pattern":"fn main","path":"/repo/src"})),
            "Searching src for fn main"
        );
        assert_eq!(
            step("mcp__ryn__ryn_files", json!({"path":"README.md"})),
            "Using ryn_files · README.md"
        );
        assert_eq!(
            step("mcp__memory__memory_read", json!({})),
            "Using memory_read"
        );
        assert_eq!(
            step("TodoWrite", json!({"todos":[]})),
            "Updating the to-do list"
        );
        let long = step("Bash", json!({"command":"x".repeat(400)}));
        assert_eq!(long.chars().count(), LINE + 2);
        assert!(long.ends_with(" …"));

        let item = |item| codex_step(&item, folder);
        assert_eq!(
            item(json!({"type":"fileChange","changes":[{"path":"/repo/a.rs","diff":"secret"},{"path":"/repo/b.rs"}]})).as_deref(),
            Some("Editing a.rs and 1 more")
        );
        assert_eq!(
            item(json!({"type":"mcpToolCall","tool":"memory_read","arguments":{"path":"notes.md"},"result":"secret"})).as_deref(),
            Some("Using memory_read · notes.md")
        );
        assert_eq!(item(json!({"type":"reasoning","summary":["hm"]})), None);
    }

    fn claude(lines: &[Value]) -> Vec<Event> {
        lines
            .iter()
            .enumerate()
            .flat_map(|(i, item)| claude_events(item, i as i64, Path::new("/repo")))
            .collect()
    }

    fn session() -> Vec<Value> {
        let line = |kind: &str, at: &str, content: Value| json!({"type":kind,"timestamp":at,"message":{"role":kind,"content":content}});
        vec![
            line("user", "2026-12-24T10:00:00Z", json!("Fix the navbar")),
            line(
                "assistant",
                "2026-12-24T10:00:01Z",
                json!([{"type":"thinking","thinking":""},{"type":"thinking","thinking":"Find it first."}]),
            ),
            line(
                "assistant",
                "2026-12-24T10:00:02Z",
                json!([{"type":"tool_use","name":"Read","input":{"file_path":"/repo/nav.rs"}}]),
            ),
            line(
                "user",
                "2026-12-24T10:00:03Z",
                json!([{"type":"tool_result","content":"secret file"}]),
            ),
            line(
                "assistant",
                "2026-12-24T10:00:04Z",
                json!([{"type":"text","text":"Found it."}]),
            ),
            line(
                "assistant",
                "2026-12-24T10:00:05Z",
                json!([{"type":"tool_use","name":"Bash","input":{"command":"cargo test"}}]),
            ),
            line(
                "assistant",
                "2026-12-24T10:00:09Z",
                json!([{"type":"text","text":"Fixed."}]),
            ),
            line("user", "2026-12-24T10:01:00Z", json!("Thanks")),
            line(
                "assistant",
                "2026-12-24T10:01:02Z",
                json!([{"type":"text","text":"You're welcome."}]),
            ),
        ]
    }

    #[test]
    fn claude_sessions_give_steps_per_reply_and_per_turn() {
        let mut segments = Segments::default();
        let replies = claude(&session())
            .into_iter()
            .filter_map(|event| segments.feed(event))
            .collect::<Vec<_>>();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0].0, 4);
        assert_eq!(
            replies[0].1.steps,
            [
                Step::Thinking("Find it first.".into()),
                Step::Tool("Reading nav.rs".into())
            ]
        );
        assert_eq!(replies[0].1.seconds, Some(4));
        assert_eq!(replies[1].0, 6);
        assert_eq!(
            replies[1].1.steps,
            [Step::Tool("Running cargo test".into())]
        );
        assert_eq!(replies[1].1.seconds, Some(5));

        let turns = turns(claude(&session()));
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].0, "Fixed.");
        assert_eq!(turns[0].1.steps.len(), 3);
        assert_eq!(turns[0].1.seconds, Some(9));
        assert!(turns[1].1.steps.is_empty());
        assert!(same_reply("Found it.\n\nFixed.", "Fixed."));
        assert!(!same_reply("Fixed.", ""));
    }

    #[test]
    fn older_chats_get_steps_from_provider_sessions_once() {
        let root = tempfile::tempdir().unwrap();
        let sources = Sources {
            claude: root.path().join("claude/projects"),
            codex: root.path().join("codex"),
        };
        let db = History::open(root.path()).unwrap();
        let chat = |id: &str, native: &str| Chat {
            id: id.into(),
            folder: "/repo".into(),
            profile: "Claude".into(),
            native_id: native.into(),
        };
        let text = |position, role: &str, text: &str| Message {
            position,
            role: role.into(),
            text: text.into(),
        };
        // A managed Claude chat: one saved reply per turn, matched by its text.
        let claude_id = gtk::glib::uuid_string_random().to_string();
        let managed = chat("managed", &claude_id);
        db.store(
            &managed,
            &[
                text(1, "user", "Fix the navbar"),
                text(2, "assistant", "Fixed."),
                text(3, "user", "Thanks"),
                text(4, "assistant", "You're welcome."),
            ],
        )
        .unwrap();
        db.0.query(
            "INSERT INTO ryn_runs(chat,agent,model,effort,remote,delegated,state) VALUES('managed','claude','','',?,0,'Completed')",
            &[&claude_id],
        )
        .unwrap();
        let folder = sources.claude.join("-repo");
        fs::create_dir_all(&folder).unwrap();
        let mut file = fs::File::create(folder.join(format!("{claude_id}.jsonl"))).unwrap();
        for line in session() {
            let mut line = line;
            line["sessionId"] = json!(claude_id);
            writeln!(file, "{line}").unwrap();
        }

        // A terminal Codex transcript: replies saved at their rollout ordinals.
        fs::create_dir_all(&sources.codex).unwrap();
        let codex_db = sources.codex.join("thread_history_1.sqlite");
        fs::File::create(&codex_db).unwrap();
        let codex = crate::sqlite::Connection::open(&codex_db, false).unwrap();
        codex
            .query(
                "CREATE TABLE thread_items (thread_id TEXT, rollout_ordinal INTEGER, created_at_ms INTEGER, item_type TEXT, item_json TEXT)",
                &[],
            )
            .unwrap();
        for (ordinal, kind, item) in [
            (
                1,
                "userMessage",
                json!({"type":"userMessage","content":"Run tests"}),
            ),
            (
                2,
                "reasoning",
                json!({"type":"reasoning","summary":["Tests first."],"content":[]}),
            ),
            (
                3,
                "commandExecution",
                json!({"type":"commandExecution","command":"cargo test","aggregatedOutput":"secret output"}),
            ),
            (
                4,
                "agentMessage",
                json!({"type":"agentMessage","text":"All pass."}),
            ),
        ] {
            codex
                .query(
                    "INSERT INTO thread_items VALUES('thread',?,?,?,?)",
                    &[
                        &ordinal.to_string(),
                        &(ordinal * 1000).to_string(),
                        kind,
                        &item.to_string(),
                    ],
                )
                .unwrap();
        }
        let terminal = chat("terminal", "thread");
        db.store(
            &terminal,
            &[
                text(1, "user", "Run tests"),
                text(4, "assistant", "All pass."),
            ],
        )
        .unwrap();
        db.store(&chat("missing", "gone"), &[text(1, "assistant", "Hi")])
            .unwrap();

        // A reply saved with bare tool names gets the named steps; one with
        // reasoning keeps what it has.
        db.save_thinking(
            "terminal",
            4,
            r#"{"steps":[{"kind":"tool","text":"Using Bash"}]}"#,
        )
        .unwrap();
        db.store(
            &managed,
            &[text(5, "user", "Again"), text(6, "assistant", "Kept")],
        )
        .unwrap();
        db.save_thinking(
            "managed",
            6,
            r#"{"steps":[{"kind":"thinking","text":"Live"}]}"#,
        )
        .unwrap();
        let mut changed = import(root.path(), &sources).unwrap();
        changed.sort();
        assert_eq!(changed, ["managed", "terminal"]);
        let managed_steps = db.thinking("managed", 0).unwrap();
        let mut positions = managed_steps.keys().collect::<Vec<_>>();
        positions.sort();
        assert_eq!(positions, [&2, &6]);
        assert!(managed_steps[&6].contains("Live"));
        let record: Record = serde_json::from_str(&managed_steps[&2]).unwrap();
        assert_eq!(record.steps.len(), 3);
        assert_eq!(record.seconds, Some(9));
        let terminal_steps = db.thinking("terminal", 0).unwrap();
        assert!(
            terminal_steps[&4].contains("Tests first.")
                && terminal_steps[&4].contains("Running cargo test")
        );
        assert!(!terminal_steps[&4].contains("Using Bash"));
        assert!(bare(&terminal_steps[&4]).is_none());
        assert_eq!(
            bare(r#"{"steps":[{"kind":"tool","text":"Using mcp__memory__memory_read"}]}"#),
            Some(1)
        );
        for chain in managed_steps.values().chain(terminal_steps.values()) {
            assert!(!chain.contains("secret"));
        }
        // Each chat is looked up once.
        db.0.query("DELETE FROM message_thinking", &[]).unwrap();
        assert!(import(root.path(), &sources).unwrap().is_empty());
        assert!(db.thinking("managed", 0).unwrap().is_empty());
    }
}

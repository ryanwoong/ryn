use crate::{
    history::{Chat, History, Message, TerminalProfile},
    profile::{Agent, Launch, Profile},
    sqlite::Connection,
    traces::{self, message_text},
};
use gtk::glib;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

enum Source {
    Claude {
        projects: PathBuf,
        file: Option<PathBuf>,
    },
    Codex {
        home: PathBuf,
    },
}

pub struct Capture {
    chat: Chat,
    profile: TerminalProfile,
    source: Source,
    cursor: i64,
    /// Steps since the last reply, carried between reads of a Claude session.
    segments: traces::Segments,
}

impl Capture {
    pub fn prepare(
        profile: &Agent,
        folder: &Path,
        launch: &mut Launch,
        resume: Option<(String, String)>,
    ) -> Result<Option<Self>, String> {
        let restoring = resume.is_some();
        let (id, mut native_id) =
            resume.unwrap_or_else(|| (glib::uuid_string_random().to_string(), String::new()));
        if restoring && !glib::uuid_string_is_valid(&native_id) {
            return Err(
                "The original session ID is unavailable. Your saved messages are still available."
                    .into(),
            );
        }
        let home = |var: &str, default: &str| {
            launch
                .environment
                .get(OsStr::new(var))
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    launch
                        .environment
                        .get(OsStr::new("HOME"))
                        .map(PathBuf::from)
                        .unwrap_or_else(glib::home_dir)
                        .join(default)
                })
        };
        let source = match profile.kind {
            Profile::Native | Profile::Shell | Profile::Custom => return Ok(None),
            Profile::Claude => {
                let projects = home("CLAUDE_CONFIG_DIR", ".claude").join("projects");
                let file = if restoring {
                    let file = claude_file(&projects, &native_id)?.ok_or(
                        "Claude no longer has this session in the configured folder. Your saved messages are still available."
                    )?;
                    launch
                        .argv
                        .extend(["--resume".into(), native_id.clone().into()]);
                    Some(file)
                } else {
                    native_id = id.clone();
                    launch
                        .argv
                        .extend(["--session-id".into(), id.clone().into()]);
                    None
                };
                Source::Claude { projects, file }
            }
            Profile::Codex => {
                let home = home("CODEX_HOME", ".codex");
                launch.argv.push("--no-daemon".into());
                if restoring {
                    let path = home.join("thread_history_1.sqlite");
                    if !path.is_file()
                        || Connection::open(&path, true)?
                            .query(
                                "SELECT 1 FROM thread_items WHERE thread_id=? LIMIT 1",
                                &[&native_id],
                            )?
                            .is_empty()
                    {
                        return Err("Codex no longer has this thread in the configured folder. Your saved messages are still available.".into());
                    }
                    launch
                        .argv
                        .extend(["resume".into(), native_id.clone().into()]);
                }
                Source::Codex { home }
            }
        };
        Ok(Some(Self {
            profile: TerminalProfile {
                agent: profile.id.clone(),
                kind: profile.kind.name().into(),
                model: profile.options.model.clone(),
                effort: profile.options.reasoning.clone(),
            },
            chat: Chat {
                id,
                folder: folder.to_string_lossy().into_owned(),
                profile: profile.name.clone(),
                native_id,
            },
            source,
            cursor: -1,
            segments: Default::default(),
        }))
    }

    fn sync(&mut self, history: &History, pid: i32) -> Result<bool, String> {
        let folder = PathBuf::from(&self.chat.folder);
        let (next, messages, steps) = match &mut self.source {
            Source::Codex { home } => {
                if self.chat.native_id.is_empty() {
                    let Some(id) = codex_thread(home, pid)? else {
                        return Ok(false);
                    };
                    self.chat.native_id = id;
                }
                let (next, messages) = codex_batch(home, &self.chat.native_id, self.cursor)?;
                // Codex updates items in place, so read the thread's steps again.
                let steps = if messages.is_empty() {
                    Vec::new()
                } else {
                    codex_steps(home, &self.chat.native_id, &folder)?
                };
                (next, messages, steps)
            }
            Source::Claude { projects, file } => {
                if file.is_none() {
                    *file = claude_file(projects, &self.chat.native_id)?;
                }
                let Some(path) = file else { return Ok(false) };
                let (next, lines) =
                    claude_lines(path, Some(&self.chat.native_id), self.cursor.max(0))?;
                let mut messages = Vec::new();
                let mut steps = Vec::new();
                for (position, item) in lines {
                    let role = item["type"].as_str().unwrap_or_default();
                    if let Some(text) = message_text(&item["message"]["content"]) {
                        messages.push(Message {
                            position,
                            role: role.into(),
                            text,
                        });
                    }
                    for event in traces::claude_events(&item, position, &folder) {
                        steps.extend(self.segments.feed(event));
                    }
                }
                (next, messages, steps)
            }
        };
        history.store_batch(&self.chat, &messages, Some(&self.profile))?;
        for (position, record) in steps {
            let json = serde_json::to_string(&record).map_err(|e| e.to_string())?;
            history.save_steps(&self.chat.id, &position.to_string(), &json)?;
        }
        self.cursor = next;
        Ok(!messages.is_empty())
    }
}

fn codex_thread(home: &Path, pid: i32) -> Result<Option<String>, String> {
    let locks = home.join("thread-writer-locks");
    let locks = locks.canonicalize().unwrap_or(locks);
    let fds = fs::read_dir(format!("/proc/{pid}/fd")).map_err(|e| e.to_string())?;
    let mut candidates = fds
        .flatten()
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .filter(|path| {
            path.parent() == Some(&locks) && path.extension() == Some(OsStr::new("lock"))
        })
        .filter_map(|path| path.file_stem()?.to_str().map(String::from))
        .filter(|id| glib::uuid_string_is_valid(id));
    let first = candidates.next();
    if candidates.next().is_some() {
        return Err("Ambiguous Codex thread".into());
    }
    Ok(first)
}

fn codex_batch(home: &Path, id: &str, cursor: i64) -> Result<(i64, Vec<Message>), String> {
    let path = home.join("thread_history_1.sqlite");
    if !path.exists() {
        return Ok((cursor, Vec::new()));
    }
    let db = Connection::open(&path, true)?;
    let rows = db.query(
        "SELECT updated_at_ordinal,rollout_ordinal,item_json FROM thread_items
        WHERE thread_id=? AND updated_at_ordinal>? AND item_type IN ('userMessage','agentMessage')
        ORDER BY updated_at_ordinal",
        &[id, &cursor.to_string()],
    )?;
    let mut next = cursor;
    let mut messages = Vec::new();
    for row in rows {
        next = row[0].parse().map_err(|_| "Invalid Codex update number")?;
        let position = row[1].parse().map_err(|_| "Invalid Codex message number")?;
        let item: Value = serde_json::from_str(&row[2]).map_err(|_| "Invalid Codex message")?;
        let (role, body) = match item["type"].as_str() {
            Some("userMessage") => ("user", &item["content"]),
            Some("agentMessage") => ("assistant", &item["text"]),
            _ => continue,
        };
        if let Some(text) = message_text(body) {
            messages.push(Message {
                position,
                role: role.into(),
                text,
            });
        }
    }
    Ok((next, messages))
}

/// The steps before each reply in Codex thread `id`.
fn codex_steps(home: &Path, id: &str, folder: &Path) -> Result<Vec<(i64, traces::Record)>, String> {
    let rows = traces::codex_rows(
        &Connection::open(&home.join("thread_history_1.sqlite"), true)?,
        id,
    )?;
    let mut segments = traces::Segments::default();
    Ok(traces::codex_events(&rows, folder)
        .into_iter()
        .filter_map(|event| segments.feed(event))
        .collect())
}

pub fn claude_file(projects: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    let dirs = match fs::read_dir(projects) {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let filename = format!("{id}.jsonl");
    Ok(dirs
        .flatten()
        .map(|dir| dir.path().join(&filename))
        .find(|path| path.is_file()))
}

/// The complete user and assistant records of a Claude session file from
/// byte `cursor` on, each with its byte offset, and the offset to read from
/// next. With `session`, only that session's own records are kept.
pub fn claude_lines(
    path: &Path,
    session: Option<&str>,
    cursor: i64,
) -> Result<(i64, Vec<(i64, Value)>), String> {
    let mut reader = BufReader::new(fs::File::open(path).map_err(|e| e.to_string())?);
    reader
        .seek(SeekFrom::Start(cursor as u64))
        .map_err(|e| e.to_string())?;
    let mut next = cursor;
    let mut records = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        // Claude may still be writing the final record. Retry it from its initial byte.
        if n == 0 || !line.ends_with(b"\n") {
            break;
        }
        let position = next;
        next += n as i64;
        let Ok(item) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if session.is_some_and(|id| item["sessionId"] != id)
            || ["isMeta", "isSidechain", "isCompactSummary"]
                .iter()
                .any(|key| item[*key] == true)
        {
            continue;
        }
        let Some(role @ ("user" | "assistant")) = item["type"].as_str() else {
            continue;
        };
        if item["message"]["role"] != role {
            continue;
        }
        records.push((position, item));
    }
    Ok((next, records))
}

pub struct Recorder {
    pub id: String,
    pub control: Sender<Option<i32>>,
    worker: Option<thread::JoinHandle<()>>,
    pending_title: Arc<Mutex<Option<String>>>,
}

impl Recorder {
    pub fn rename(&self, db: &History, title: &str) -> Result<(), String> {
        let mut pending = self.pending_title.lock().unwrap();
        *pending = if db.rename(&self.id, title)? {
            None
        } else {
            Some(title.to_owned())
        };
        Ok(())
    }

    pub fn start(mut capture: Capture, data: PathBuf) -> (Self, Receiver<String>) {
        let id = capture.chat.id.clone();
        let (control, rx) = mpsc::channel();
        let (status, updates) = mpsc::channel();
        let pending_title = Arc::new(Mutex::new(None::<String>));
        let pending = pending_title.clone();
        let worker = thread::spawn(move || {
            let Ok(Some(pid)) = rx.recv() else { return };
            let history = match History::open(&data) {
                Ok(history) => history,
                Err(e) => {
                    let _ = status.send(format!("Could not save messages ({e})"));
                    return;
                }
            };
            let mut finished = false;
            let mut saved = false;
            let mut ticks = 0;
            let mut previous = String::new();
            loop {
                let result = capture.sync(&history, pid).and_then(|changed| {
                    if changed {
                        let mut title = pending.lock().unwrap();
                        if let Some(name) = title.as_deref() {
                            history.rename(&capture.chat.id, name)?;
                            title.take();
                        }
                    }
                    Ok(changed)
                });
                let text = match result {
                    Ok(changed) => {
                        saved |= changed;
                        if saved {
                            "Messages saved locally".to_string()
                        } else if finished {
                            "No messages saved".into()
                        } else if ticks > 12 && capture.chat.native_id.is_empty() {
                            "Waiting for a Codex thread".into()
                        } else {
                            "Waiting for messages".into()
                        }
                    }
                    Err(e) => format!("Could not save messages ({e})"),
                };
                if text != previous {
                    let _ = status.send(text.clone());
                    previous = text;
                }
                if finished {
                    break;
                }
                ticks += 1;
                let delay = if capture.chat.native_id.is_empty() {
                    200
                } else {
                    1000
                };
                finished = !matches!(
                    rx.recv_timeout(Duration::from_millis(delay)),
                    Err(RecvTimeoutError::Timeout)
                );
            }
        });
        (
            Self {
                id,
                control,
                worker: Some(worker),
                pending_title,
            },
            updates,
        )
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.control.send(None);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs::File, io::Write, os::unix::fs::PermissionsExt};

    fn launch(root: &Path) -> Launch {
        Launch {
            argv: vec!["agent".into()],
            environment: [
                ("CLAUDE_CONFIG_DIR".into(), root.into()),
                ("CODEX_HOME".into(), root.into()),
            ]
            .into(),
        }
    }

    #[test]
    fn claude_keeps_only_conversation_text_and_survives_source_removal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data = root.join("data");
        let mut launch = launch(root);
        let mut capture = Capture::prepare(&Profile::Claude.into(), root, &mut launch, None)
            .unwrap()
            .unwrap();
        let id = capture.chat.id.clone();
        assert_eq!(launch.argv, ["agent", "--session-id", &id]);
        let db = History::open(&data).unwrap();
        assert!(!capture.sync(&db, 0).unwrap());
        assert!(db.list().unwrap().is_empty());
        let folder = root.join("projects/demo");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{id}.jsonl"));
        let mut file = File::create(&path).unwrap();
        let prompt = "What's the plan?\n日本語";
        let user = json!({"type":"user","sessionId":id,"message":{"role":"user","content":prompt}});
        for flag in ["isMeta", "isSidechain", "isCompactSummary"] {
            let mut hidden = user.clone();
            hidden[flag] = json!(true);
            writeln!(file, "{hidden}").unwrap();
        }
        let mut other = user.clone();
        other["sessionId"] = json!("unrelated");
        writeln!(file, "{other}\n{user}").unwrap();
        let tools = json!({"type":"user","sessionId":id,"message":{"role":"user","content":[{"type":"tool_result","content":"private"}]}});
        writeln!(file, "{tools}").unwrap();
        let read =
            json!({"type":"tool_use","name":"Read","input":{"file_path":root.join("src/main.rs")}});
        let agent = json!({"type":"assistant","sessionId":id,"message":{"role":"assistant","content":[{"type":"thinking","thinking":"Planning"},read,{"type":"text","text":"First"},{"type":"text","text":"Second"}]}});
        write!(file, "{agent}").unwrap();
        assert!(capture.sync(&db, 0).unwrap());
        assert_eq!(db.read(&id).unwrap().len(), 1);
        writeln!(file).unwrap();
        assert!(capture.sync(&db, 0).unwrap());
        assert!(!capture.sync(&db, 0).unwrap());
        // The steps keep the reasoning and the file read, never the tool result.
        let steps = db.thinking(&id, 0).unwrap();
        assert_eq!(steps.len(), 1);
        let chain = steps.values().next().unwrap();
        assert!(chain.contains("Planning") && chain.contains("Reading src/main.rs"));
        assert!(!chain.contains("private"));
        let mut resumed_launch = self::launch(root);
        let mut resumed = Capture::prepare(
            &Profile::Claude.into(),
            root,
            &mut resumed_launch,
            Some((id.clone(), id.clone())),
        )
        .unwrap()
        .unwrap();
        assert_eq!(resumed_launch.argv, ["agent", "--resume", &id]);
        assert!(resumed.sync(&db, 0).unwrap());
        assert_eq!(db.read(&id).unwrap().len(), 2);
        drop(db);
        fs::remove_file(path).unwrap();
        assert!(
            Capture::prepare(
                &Profile::Claude.into(),
                root,
                &mut self::launch(root),
                Some((id.clone(), id.clone()))
            )
            .is_err()
        );
        assert_eq!(
            data.join("ryn.db").metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        let db = History::open(&data).unwrap();
        let chats = db.list().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].profile, "Claude");
        assert_eq!(
            chats[0].terminal.as_ref().unwrap().agent,
            capture.profile.agent
        );
        assert!(!chats[0].managed);
        assert_eq!(chats[0].title, "What's the plan? 日本語");
        let saved = db.read(&id).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].text, prompt);
        assert_eq!(saved[1].role, "assistant");
        assert_eq!(saved[1].text, "First\nSecond");
    }

    #[test]
    fn codex_uses_only_the_owned_thread_and_updates_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut launch = launch(root);
        let mut capture = Capture::prepare(&Profile::Codex.into(), root, &mut launch, None)
            .unwrap()
            .unwrap();
        let pid = std::process::id() as i32;
        let history = History::open(&root.join("data")).unwrap();
        let locks = root.join("thread-writer-locks");
        fs::create_dir(&locks).unwrap();
        let id = glib::uuid_string_random().to_string();
        let other = glib::uuid_string_random().to_string();
        let _owned = File::create(locks.join(format!("{id}.lock"))).unwrap();
        let extra = File::create(locks.join(format!("{other}.lock"))).unwrap();
        assert!(capture.sync(&history, pid).is_err());
        drop(extra);
        let path = root.join("thread_history_1.sqlite");
        File::create(&path).unwrap();
        let native = Connection::open(&path, false).unwrap();
        native.query("CREATE TABLE thread_items(thread_id TEXT,updated_at_ordinal INTEGER,rollout_ordinal INTEGER,item_type TEXT,item_json TEXT)", &[]).unwrap();
        let add = |thread: &str, ordinal: &str, item: Value| {
            native
                .query(
                    "INSERT INTO thread_items VALUES (?, ?, ?, ?, ?)",
                    &[
                        thread,
                        ordinal,
                        ordinal,
                        item["type"].as_str().unwrap(),
                        &item.to_string(),
                    ],
                )
                .unwrap();
        };
        add(&other, "1", json!({"type":"agentMessage","text":"private"}));
        add(
            &id,
            "1",
            json!({"type":"userMessage","content":[{"type":"text","text":"hello"}]}),
        );
        add(
            &id,
            "2",
            json!({"type":"commandExecution","text":"private"}),
        );
        add(&id, "3", json!({"type":"agentMessage","text":"partial"}));
        assert!(capture.sync(&history, pid).unwrap());
        assert_eq!(capture.chat.native_id, id);
        native
            .query(
                "UPDATE thread_items SET updated_at_ordinal=4,item_json=? WHERE rollout_ordinal=3",
                &[&json!({"type":"agentMessage","text":"complete"}).to_string()],
            )
            .unwrap();
        assert!(capture.sync(&history, pid).unwrap());
        assert!(!capture.sync(&history, pid).unwrap());
        let chat = &capture.chat.id;
        let messages = history.read(chat).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text, "hello");
        assert_eq!(messages[1].text, "complete");
        let mut resumed_launch = self::launch(root);
        let mut resumed = Capture::prepare(
            &Profile::Codex.into(),
            root,
            &mut resumed_launch,
            Some((chat.clone(), id.clone())),
        )
        .unwrap()
        .unwrap();
        assert_eq!(resumed_launch.argv, ["agent", "--no-daemon", "resume", &id]);
        resumed.sync(&history, pid).unwrap();
        assert_eq!(history.read(chat).unwrap(), messages);
        assert_eq!(history.list().unwrap().len(), 1);
        history.delete(chat).unwrap();
        assert!(
            history
                .0
                .query("SELECT chat FROM terminal_profiles", &[])
                .unwrap()
                .is_empty()
        );
        assert!(history.list().unwrap().is_empty());
        assert!(history.read(chat).unwrap().is_empty());
        assert_eq!(codex_batch(root, &id, -1).unwrap().1, messages);
    }

    #[test]
    fn local_terminal_has_no_recorder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut launch = launch(root);
        assert!(
            Capture::prepare(&Profile::Shell.into(), root, &mut launch, None)
                .unwrap()
                .is_none()
        );
        assert!(
            Capture::prepare(&Profile::Custom.into(), root, &mut launch, None)
                .unwrap()
                .is_none()
        );
        assert_eq!(launch.argv, ["agent"]);
    }
}

pub mod cli;
pub mod mcp;
pub mod models;
mod native;
use crate::{
    profile::{Agent, Profile},
    workspace::{Result, Workspace},
};
pub use native::{catalog, probe};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tokio::sync::oneshot;

pub struct Turn {
    pub agent: Agent,
    pub workspace: Workspace,
    pub folder: PathBuf,
    pub config: PathBuf,
    pub main: bool,
    pub instructions: String,
    pub history: Vec<Value>,
    pub remote: String,
    pub message: String,
    pub context: String,
    pub command: Option<crate::skills::Request>,
    pub tools: Vec<Value>,
    /// Token limits the provider reported for this model, if any.
    pub limits: models::Limits,
    pub events: Events,
}
#[derive(Default)]
pub struct Output {
    pub text: String,
    pub remote: String,
    pub tokens: u64,
}

pub enum Event {
    Bridge(mcp::Activity),
    Delta(String),
    /// Reasoning text, kept apart from the answer.
    Thinking(String),
    Progress(String),
    Call(String, Value, oneshot::Sender<Result<Value>>),
    Approval(String, oneshot::Sender<bool>),
    /// You approved Claude's plan, so the chat leaves plan mode.
    PlanApproved,
    Done(Result<Output>),
}
#[derive(Clone)]
pub struct Events(pub async_channel::Sender<Event>);
impl Events {
    async fn send(&self, event: Event) -> Result<()> {
        self.0
            .send(event)
            .await
            .map_err(|_| "Session ended.".into())
    }
    pub async fn call(&self, name: &str, args: Value) -> Result<Value> {
        let (send, recv) = oneshot::channel();
        self.send(Event::Call(name.to_owned(), args, send)).await?;
        recv.await.map_err(|_| "Session ended.")?
    }
    async fn approve(&self, message: String) -> Result<bool> {
        let (send, recv) = oneshot::channel();
        self.send(Event::Approval(message, send)).await?;
        recv.await.map_err(|_| "Session ended.".into())
    }
}
pub fn run<T>(f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(f)
}
impl Turn {
    pub fn start(self, cancel: oneshot::Receiver<()>) {
        std::thread::spawn(move || {
            let events = self.events.clone();
            let result = run(async {
                let task = async {
                    match self.agent.kind {
                        Profile::Native => native::complete(self).await,
                        Profile::Codex | Profile::Claude => cli::complete(self).await,
                        _ => Err("Custom terminals do not support managed chats.".into()),
                    }
                };
                tokio::select! {
                _=cancel=>Err("Stopped".into()),
                r=tokio::time::timeout(Duration::from_secs(3600),task)=>r.map_err(|_|"The turn exceeded one hour.")?
                }
            });
            let _ = events.0.send_blocking(Event::Done(result));
        });
    }
}
fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}
struct Process {
    child: tokio::process::Child,
    lines: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
}
impl Process {
    fn start(command: &mut tokio::process::Command) -> Result<Self> {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Could not run agent or tool ({e})"))?;
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Ok(Self { child, lines })
    }
    async fn send(&mut self, v: Value) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{v}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())
    }
    async fn read(&mut self) -> Result<Value> {
        let line=self.lines.next_line().await.map_err(|e|e.to_string())?.ok_or("Agent or MCP server closed the connection. Check the profile, login and CLI version.")?;
        serde_json::from_str(&line)
            .map_err(|_| "Expected a JSON message from the agent or MCP server.".into())
    }
    async fn request(&mut self, id: u64, method: &str, args: Value) -> Result<Value> {
        self.send(rpc(id, method, args)).await?;
        loop {
            let msg = self.read().await?;
            if msg["id"] == id && msg.get("method").is_none() {
                if let Some(error) = msg.get("error") {
                    return Err(format!("{method} failed ({error})"));
                }
                return Ok(msg["result"].clone());
            }
            if msg.get("id").is_some() && msg.get("method").is_some() {
                self.send(json!({"id":msg["id"],"jsonrpc":"2.0","error":{"code":-32601,"message":"Unsupported request"}})).await?;
            }
        }
    }
}

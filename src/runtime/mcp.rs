use super::{Event, Events, Process, Turn};
use crate::{
    tools::policy,
    workspace::{Policy, Result},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    os::unix::net::UnixStream,
    path::Path,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub fn proxy(socket: &Path) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    let mut replies = io::BufReader::new(stream.try_clone()?);
    for line in io::stdin().lock().lines() {
        let line = line?;
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        writeln!(stream, "{msg}")?;
        if msg.get("id").is_some() {
            let mut reply = String::new();
            if replies.read_line(&mut reply)? == 0 {
                break;
            }
            print!("{reply}");
            io::stdout().flush()?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Listening,
    Connected,
    Disconnected,
    Failed,
}

pub struct Bridge {
    _dir: tempfile::TempDir,
    listener: tokio::task::JoinHandle<()>,
    pub path: String,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.listener.abort();
    }
}
impl Bridge {
    pub async fn start(tools: Vec<Value>, events: Events) -> Result<Self> {
        let bridge = Self::bind(tools, events.clone());
        events
            .send(Event::Bridge(if bridge.is_ok() {
                Activity::Listening
            } else {
                Activity::Failed
            }))
            .await?;
        bridge
    }
    fn bind(tools: Vec<Value>, events: Events) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let path = dir.path().join("mcp");
        let listener = tokio::net::UnixListener::bind(&path).map_err(|e| e.to_string())?;
        let listener = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let events = events.clone();
                let tools = tools.clone();
                tokio::spawn(async move {
                    let (reader, mut writer) = stream.into_split();
                    let mut lines = BufReader::new(reader).lines();
                    let mut connected = false;
                    while let Ok(Some(s)) = lines.next_line().await {
                        let Ok(msg) = serde_json::from_str::<Value>(&s) else {
                            break;
                        };
                        if msg.get("id").is_none() {
                            continue;
                        }
                        let initialize = msg["method"] == "initialize";
                        let reply = dispatch(&tools, &events, msg).await;
                        if writer
                            .write_all(format!("{reply}\n").as_bytes())
                            .await
                            .is_err()
                        {
                            break;
                        }
                        if initialize && !connected {
                            if events
                                .send(Event::Bridge(Activity::Connected))
                                .await
                                .is_err()
                            {
                                break;
                            }
                            connected = true;
                        }
                    }
                    if connected {
                        let _ = events.send(Event::Bridge(Activity::Disconnected)).await;
                    }
                });
            }
            let _ = events.send(Event::Bridge(Activity::Failed)).await;
        });
        Ok(Self {
            _dir: dir,
            listener,
            path: path.to_string_lossy().into(),
        })
    }
}

async fn discover(client: &mut Process) -> Result<Value> {
    let init = json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ryn","version":env!("CARGO_PKG_VERSION")}});
    client.request(1, "initialize", init).await?;
    client
        .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .await?;
    client.request(2, "tools/list", json!({})).await
}

pub fn test_bridge() -> Result<()> {
    super::run(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let tools = vec![json!({"name":"ryn_test","inputSchema":{"type":"object"}})];
            let (tx, _rx) = async_channel::unbounded();
            let bridge = Bridge::start(tools.clone(), Events(tx)).await?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut client = Process::start(
                tokio::process::Command::new(exe)
                    .arg("mcp")
                    .arg(&bridge.path),
            )?;
            let list = discover(&mut client).await?;
            if list["tools"] != json!(tools) {
                return Err("Unexpected tool list from the local bridge.".into());
            }
            client.request(3, "ping", json!({})).await?;
            let status = client.child.wait().await.map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("Local bridge exited with {status}."));
            }
            Ok(())
        })
        .await
        .map_err(|_| "Local bridge test timed out.")?
    })
}

async fn dispatch(tools: &[Value], events: &Events, msg: Value) -> Value {
    let mut reply = json!({"jsonrpc":"2.0","id":msg["id"]});
    let p = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => {
            json!({"protocolVersion":"2025-06-18","serverInfo":{"name":"ryn","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools}),
        "tools/call" if tools.iter().any(|t| t["name"] == p["name"]) => {
            let args = p.get("arguments").cloned().unwrap_or(json!({}));
            let result = events
                .call(p["name"].as_str().unwrap_or_default(), args)
                .await;
            let error = result.is_err();
            let text = result.map(|v| v.to_string()).unwrap_or_else(|e| e);
            json!({"content":[{"type":"text","text":text}],"isError":error})
        }
        _ => {
            reply["error"] = json!({"code":-32601,"message":"Unavailable method or tool"});
            return reply;
        }
    };
    reply["result"] = result;
    reply
}
pub struct Servers {
    clients: HashMap<String, Process>,
    names: HashMap<String, (String, String)>,
    pub tools: Vec<Value>,
}
impl Servers {
    pub async fn start(turn: &Turn) -> Result<Self> {
        let mut s = Self {
            clients: HashMap::new(),
            names: HashMap::new(),
            tools: turn.tools.clone(),
        };
        if policy(&turn.workspace, &turn.agent, turn.main, "external") == Policy::Deny {
            return Ok(s);
        }
        for name in &turn.agent.options.servers {
            let cmd = turn
                .workspace
                .servers
                .get(name)
                .ok_or_else(|| format!("Missing MCP server {name}"))?;
            let argv = shell_words::split(cmd).map_err(|e| e.to_string())?;
            let mut command =
                tokio::process::Command::new(argv.first().ok_or("Missing MCP command.")?);
            command.args(&argv[1..]).current_dir(&turn.folder);
            let mut client = Process::start(&mut command)?;
            let list = discover(&mut client).await?;
            for tool in list["tools"].as_array().ok_or("Invalid MCP tool list.")? {
                let orig = tool["name"].as_str().ok_or("Missing tool name.")?;
                let key = format!("ext_{name}_{orig}");
                if key.len() > 64
                    || s.names
                        .insert(key.clone(), (name.clone(), orig.into()))
                        .is_some()
                {
                    return Err(format!("Invalid or duplicate tool name {key}"));
                }
                let mut tool = tool.clone();
                tool["name"] = key.into();
                s.tools.push(tool);
            }
            s.clients.insert(name.clone(), client);
        }
        Ok(s)
    }
    pub async fn call(&mut self, turn: &Turn, name: &str, args: Value) -> Result<Value> {
        if let Some((server, original)) = self.names.get(name) {
            if policy(&turn.workspace, &turn.agent, turn.main, "external") != Policy::Allow
                && !turn
                    .events
                    .approve(format!("Run MCP tool {name}?\n{args}"))
                    .await?
            {
                return Err("Declined.".into());
            }
            return self
                .clients
                .get_mut(server)
                .unwrap()
                .request(3, "tools/call", json!({"name":original,"arguments":args}))
                .await;
        }
        if !turn.tools.iter().any(|t| t["name"] == name) {
            return Err("Unknown or disabled tool.".into());
        }
        turn.events.call(name, args).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_reports_initialized_clients_and_removes_the_socket() {
        crate::runtime::run(async {
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                let (tx, rx) = async_channel::unbounded();
                let bridge = Bridge::start(vec![], Events(tx)).await.unwrap();
                assert!(matches!(
                    rx.recv().await,
                    Ok(Event::Bridge(Activity::Listening))
                ));
                let stream = tokio::net::UnixStream::connect(&bridge.path).await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let mut lines = BufReader::new(reader).lines();
                for (id, method) in [(1, "ping"), (2, "initialize"), (3, "initialize")] {
                    let msg = super::super::rpc(id, method, json!({}));
                    writer
                        .write_all(format!("{msg}\n").as_bytes())
                        .await
                        .unwrap();
                    let reply = lines.next_line().await.unwrap().unwrap();
                    let reply: Value = serde_json::from_str(&reply).unwrap();
                    assert_eq!(reply["id"], id);
                    if id == 2 {
                        assert!(matches!(
                            rx.recv().await,
                            Ok(Event::Bridge(Activity::Connected))
                        ));
                    }
                    assert!(rx.is_empty());
                }
                drop(writer);
                assert!(matches!(
                    rx.recv().await,
                    Ok(Event::Bridge(Activity::Disconnected))
                ));
                let path = bridge.path.clone();
                drop(bridge);
                assert!(!Path::new(&path).exists());
            })
            .await
            .unwrap();
            Ok(())
        })
        .unwrap()
    }

    #[test]
    fn mcp_exposes_only_the_turns_catalog() {
        let (tx, rx) = async_channel::bounded(1);
        let events = Events(tx);
        let tools = [json!({"name":"ryn_projects"})];
        crate::runtime::run(async {
            let list = dispatch(&tools, &events, json!({"id":1,"method":"tools/list"})).await;
            assert_eq!(list["result"]["tools"], json!(tools));
            let denied = dispatch(
                &tools,
                &events,
                json!({"id":2,"method":"tools/call","params":{"name":"ryn_write"}}),
            )
            .await;
            assert!(denied.get("error").is_some() && rx.is_empty());
            let worker = tokio::spawn(async move {
                let crate::runtime::Event::Call(name, _, reply) = rx.recv().await.unwrap() else {
                    panic!()
                };
                assert_eq!(name, "ryn_projects");
                reply.send(Ok(json!(["project"]))).unwrap();
            });
            let result = dispatch(
                &tools,
                &events,
                json!({"id":"3","method":"tools/call","params":{"name":"ryn_projects"}}),
            )
            .await;
            assert_eq!(result["result"]["isError"], false);
            worker.await.unwrap();
            Ok(())
        })
        .unwrap()
    }
}

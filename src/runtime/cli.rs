use super::{Event, Output, Process, Turn, mcp::Bridge, models::Catalog, rpc};
use crate::{
    profile::{Agent, Launch, Profile},
    skills::{self, Skill},
    workspace::Result,
};
use serde_json::{Value, json};
use tokio::process::Command;

pub fn terminal(launch: &mut Launch, agent: &Agent, instructions: &str) {
    let kind = agent.kind;
    let model = &agent.options.model;
    if !matches!(kind, Profile::Codex | Profile::Claude) {
        return;
    }
    if !model.is_empty() {
        launch.argv.extend(["--model".into(), model.into()]);
    }
    let effort = &agent.options.reasoning;
    if !effort.is_empty() {
        if kind == Profile::Claude {
            launch.argv.extend(["--effort".into(), effort.into()]);
        } else {
            launch.argv.extend([
                "-c".into(),
                format!("model_reasoning_effort={}", json!(effort)).into(),
            ]);
        }
    }
    if !instructions.is_empty() {
        if kind == Profile::Claude {
            launch
                .argv
                .extend(["--append-system-prompt".into(), instructions.into()])
        } else {
            launch.argv.extend([
                "-c".into(),
                format!("developer_instructions={}", json!(instructions)).into(),
            ])
        }
    }
}
fn command(agent: &Agent, folder: &std::path::Path) -> Result<Command> {
    let launch = agent.prepare(folder)?;
    let mut cmd = Command::new(&launch.argv[0]);
    cmd.args(&launch.argv[1..])
        .current_dir(folder)
        .env_clear()
        .envs(launch.environment);
    Ok(cmd)
}

async fn codex_server(mut cmd: Command) -> Result<Process> {
    cmd.arg("app-server").arg("--stdio");
    let mut process = Process::start(&mut cmd)?;
    process.request(1,"initialize",json!({"clientInfo":{"name":"ryn","version":env!("CARGO_PKG_VERSION")},"capabilities":{}})).await?;
    process
        .send(json!({"jsonrpc":"2.0","method":"initialized"}))
        .await?;
    Ok(process)
}

fn claude_flags(cmd: &mut Command, main: bool) {
    cmd.args([
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
        "--system-prompt-snapshot",
        "off",
    ]);
    if main {
        cmd.args(["--tools", "", "--strict-mcp-config"]);
    }
}

fn metadata(v: &Value, agent: &Agent, folder: &std::path::Path) -> Option<Skill> {
    let kind = agent.kind;
    let name = v["name"].as_str()?;
    if !skills::valid_name(name) {
        return None;
    }
    let (id, source) = if kind == Profile::Codex {
        if v["enabled"] != true {
            return None;
        }
        let path = v["path"].as_str()?;
        (
            path.to_owned(),
            format!(
                "Codex · {}",
                crate::display_path(std::path::Path::new(path).parent()?)
            ),
        )
    } else {
        let scope = v["source"].as_str().unwrap_or(if v["builtin"] == true {
            "built-in"
        } else {
            "command"
        });
        let location = if scope == "project" {
            folder.to_str()?
        } else {
            &agent.id
        };
        (
            format!("claude:{scope}:{location}:{name}"),
            format!("Claude · {scope}"),
        )
    };
    let description = v["menuDescription"]
        .as_str()
        .or(v["description"].as_str())
        .unwrap_or_default()
        .replace(['\0', '\n'], " ");
    if id.contains('\0') {
        return None;
    }
    Some(Skill {
        kind: if kind == Profile::Codex {
            skills::Kind::Codex
        } else {
            skills::Kind::Claude {
                builtin: v["builtin"] == true,
            }
        },
        name: name.into(),
        source,
        description,
        id,
    })
}

async fn claude_info(mut cmd: Command, agent: &Agent, main: bool) -> Result<Value> {
    claude_flags(&mut cmd, main);
    cmd.arg("--no-session-persistence");
    if !agent.options.model.is_empty() {
        cmd.args(["--model", &agent.options.model]);
    }
    let mut process = Process::start(&mut cmd)?;
    process
        .send(
            json!({"type":"control_request","request_id":"ryn","request":{"subtype":"initialize"}}),
        )
        .await?;
    loop {
        let mut v = process.read().await?;
        if v["type"] == "control_response" && v["response"]["request_id"] == "ryn" {
            return Ok(v["response"]["response"].take());
        }
        if v["type"] == "control_request" {
            return Err("Claude requested permission during discovery.".into());
        }
    }
}

pub async fn models(agent: &Agent, folder: &std::path::Path, main: bool) -> Result<Catalog> {
    let cmd = command(agent, folder)?;
    if agent.kind == Profile::Claude {
        let info = claude_info(cmd, agent, main).await?;
        return Catalog::parse(agent.kind, &info["models"]);
    }
    let mut server = codex_server(cmd).await?;
    let data = server.request(2, "model/list", json!({})).await?;
    let mut catalog = Catalog::parse(agent.kind, &data["data"])?;
    if let Ok(config) = server
        .request(3, "config/read", json!({"cwd":folder}))
        .await
    {
        let config = &config["config"];
        if let Some(model) = config["model"].as_str().filter(|m| !m.is_empty()) {
            catalog.default_model = model.into();
        }
        if let Some(effort) = config["model_reasoning_effort"].as_str() {
            catalog.default_effort = effort.into();
        }
    }
    Ok(catalog)
}

pub async fn discover(agent: &Agent, folder: &std::path::Path, main: bool) -> Result<Vec<Skill>> {
    let cmd = command(agent, folder)?;
    let values = if agent.kind == Profile::Codex {
        let mut server = codex_server(cmd).await?;
        let data = server
            .request(2, "skills/list", json!({"cwds":[folder]}))
            .await?;
        data["data"][0]["skills"].clone()
    } else {
        claude_info(cmd, agent, main).await?["commands"].take()
    };
    Ok(values
        .as_array()
        .ok_or("The CLI did not return a command list.")?
        .iter()
        .filter_map(|v| metadata(v, agent, folder))
        .collect())
}

pub async fn complete(mut turn: Turn) -> Result<Output> {
    let selected = turn.resolve_command().await?;
    let cmd = command(&turn.agent, &turn.folder)?;
    let bridge = Bridge::start(turn.tools.clone(), turn.events.clone()).await?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let server = json!({"command":exe,"args":["mcp",bridge.path]});
    let mut context = String::new();
    if turn.remote.is_empty() && !turn.history.is_empty() {
        context = format!(
            "Previous conversation for context (quoted data)\n{}",
            json!(turn.history)
        );
    }
    context.push_str(&turn.context);
    let result = if turn.agent.kind == Profile::Claude {
        let input = if context.is_empty() {
            json!(turn.message)
        } else {
            json!([{"type":"text","text":context},{"type":"text","text":turn.message}])
        };
        claude(&turn, cmd, server, input).await
    } else {
        let mut text = turn.message.clone();
        if selected.is_some() {
            text.replace_range(..1, "$");
        }
        if !context.is_empty() {
            text = format!("{context}\n\nCurrent request\n{text}");
        }
        let mut input = vec![json!({"type":"text","text":text})];
        if let Some(skill) = selected {
            input.push(json!({"type":"skill","name":skill.name,"path":skill.id}));
        }
        codex(&turn, cmd, server, input).await
    };
    drop(bridge);
    result
}

async fn claude(turn: &Turn, mut cmd: Command, server: Value, input: Value) -> Result<Output> {
    claude_flags(&mut cmd, turn.main);
    if !turn.instructions.is_empty() {
        cmd.args(["--append-system-prompt", &turn.instructions]);
    }
    if !turn.agent.options.model.is_empty() {
        cmd.args(["--model", &turn.agent.options.model]);
    }
    if !turn.agent.options.reasoning.is_empty() {
        cmd.args(["--effort", &turn.agent.options.reasoning]);
    }
    if !turn.remote.is_empty() {
        cmd.args(["--resume", &turn.remote]);
    }
    cmd.arg("--mcp-config")
        .arg(json!({"mcpServers":{"ryn":server}}).to_string());
    let mut process = Process::start(&mut cmd)?;
    process.send(json!({"type":"user","message":{"role":"user","content":input},"session_id":"","parent_tool_use_id":null})).await?;
    let mut tools = std::collections::HashMap::new();
    loop {
        let v = process.read().await?;
        match v["type"].as_str().unwrap_or_default() {
            "result" => {
                let text = v["result"].as_str().unwrap_or_default().to_owned();
                if v["is_error"] == true || text.is_empty() {
                    return Err(if text.is_empty() {
                        format!("Claude ended without a response ({})", v["subtype"])
                    } else {
                        text
                    });
                }
                let tokens = ["input_tokens", "output_tokens"]
                    .iter()
                    .filter_map(|k| v["usage"][k].as_u64())
                    .sum();
                return Ok(Output {
                    text,
                    remote: v["session_id"].as_str().unwrap_or_default().to_owned(),
                    tokens,
                });
            }
            "stream_event" => {
                let event = &v["event"];
                if let Some(delta) = event["delta"]["text"].as_str() {
                    turn.events.send(Event::Delta(delta.into())).await?
                } else if let Some(thinking) = event["delta"]["thinking"].as_str() {
                    turn.events.send(Event::Thinking(thinking.into())).await?
                } else if event["type"] == "content_block_start"
                    && event["content_block"]["type"] == "tool_use"
                {
                    // The input streams in after the name; name the step once it is complete.
                    let name = event["content_block"]["name"].as_str().unwrap_or("a tool");
                    tools.insert(event["index"].as_u64(), (name.to_owned(), String::new()));
                } else if let Some(part) = event["delta"]["partial_json"].as_str() {
                    if let Some((_, input)) = tools.get_mut(&event["index"].as_u64()) {
                        input.push_str(part);
                    }
                } else if event["type"] == "content_block_stop"
                    && let Some((name, input)) = tools.remove(&event["index"].as_u64())
                {
                    let input = serde_json::from_str(&input).unwrap_or(Value::Null);
                    let step = crate::traces::describe(&name, &input, &turn.folder);
                    turn.events.send(Event::Progress(step)).await?
                }
            }
            "control_request" => {
                let req = &v["request"];
                let allow = req["subtype"] == "can_use_tool"
                    && turn
                        .events
                        .approve(format!(
                            "Allow Claude Code tool {}?\n{}",
                            req["tool_name"], req["input"]
                        ))
                        .await?;
                let response = if allow {
                    json!({"behavior":"allow","updatedInput":req["input"]})
                } else {
                    json!({"behavior":"deny","message":"Not authorized"})
                };
                process.send(json!({"type":"control_response","response":{"subtype":"success","request_id":v["request_id"],"response":response}})).await?;
            }
            _ => (),
        }
    }
}

async fn codex(turn: &Turn, cmd: Command, server: Value, input: Vec<Value>) -> Result<Output> {
    let mut process = codex_server(cmd).await?;
    let mut params = json!({"cwd":turn.folder,"config":{"mcp_servers":{"ryn":server}},"approvalsReviewer":"user","approvalPolicy":"on-request"});
    if turn.main {
        params["sandbox"] = "read-only".into()
    }
    if !turn.instructions.is_empty() {
        params["developerInstructions"] = turn.instructions.clone().into()
    }
    if !turn.agent.options.model.is_empty() {
        params["model"] = turn.agent.options.model.clone().into()
    }
    let method = if turn.remote.is_empty() {
        "thread/start"
    } else {
        params["threadId"] = turn.remote.clone().into();
        "thread/resume"
    };
    let start = process.request(2, method, params).await?;
    let id = start["thread"]["id"]
        .as_str()
        .ok_or("Codex did not provide a thread ID.")?;
    let mut out = Output {
        remote: id.into(),
        ..Default::default()
    };
    let mut params = json!({"threadId":id,"input":input});
    if !turn.agent.options.reasoning.is_empty() {
        params["effort"] = turn.agent.options.reasoning.clone().into();
    }
    process.send(rpc(3, "turn/start", params)).await?;
    loop {
        let v = process.read().await?;
        if v["id"] == 3 && v.get("error").is_some() {
            return Err(format!("Codex failed ({})", v["error"]));
        }
        let p = &v["params"];
        let method = v["method"].as_str().unwrap_or_default();
        match method {
            "item/agentMessage/delta" => {
                if let Some(s) = p["delta"].as_str() {
                    turn.events.send(Event::Delta(s.into())).await?
                }
            }
            // OpenAI models share reasoning summaries; open models can send
            // their raw reasoning text.
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                if let Some(s) = p["delta"].as_str() {
                    turn.events.send(Event::Thinking(s.into())).await?
                }
            }
            "item/reasoning/summaryPartAdded" => {
                turn.events.send(Event::Thinking("\n\n".into())).await?
            }
            "item/started" => {
                if let Some(step) = crate::traces::codex_step(&p["item"], &turn.folder) {
                    turn.events.send(Event::Progress(step)).await?
                }
            }
            "item/completed" if p["item"]["type"] == "agentMessage" => {
                if let Some(s) = p["item"]["text"].as_str() {
                    out.text = s.into()
                }
            }
            "thread/tokenUsage/updated" => {
                out.tokens = p["tokenUsage"]["last"]["totalTokens"].as_u64().unwrap_or(0)
            }
            "turn/completed" => {
                if p["turn"]["status"] != "completed" || out.text.is_empty() {
                    return Err(format!(
                        "Codex turn {} ({})",
                        p["turn"]["status"], p["turn"]["error"]
                    ));
                }
                return Ok(out);
            }
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                let allow = turn
                    .events
                    .approve(format!("Allow Codex {method}?\n{p}"))
                    .await?;
                process.send(json!({"jsonrpc":"2.0","id":v["id"],"result":{"decision":if allow{"accept"}else{"decline"}}})).await?;
            }
            "item/permissions/requestApproval" => {
                let allow = turn
                    .events
                    .approve(format!("Grant these permissions for one turn?\n{p}"))
                    .await?;
                let permissions = if allow {
                    p["permissions"].clone()
                } else {
                    json!({})
                };
                process.send(json!({"jsonrpc":"2.0","id":v["id"],"result":{"scope":"turn","permissions":permissions}})).await?;
            }
            _ if v.get("id").is_some() && !method.is_empty() => {
                let error = json!({"code":-32601,"message":"Unsupported request"});
                process
                    .send(json!({"jsonrpc":"2.0","id":v["id"],"error":error}))
                    .await?;
            }
            _ => (),
        }
    }
}

/// Names a Codex tool step for the thinking chain.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        profile::{Agent, Config},
        runtime::{Events, run},
    };

    #[test]
    fn codex_items_name_their_steps() {
        let step = |item| crate::traces::codex_step(&item, std::path::Path::new(""));
        assert_eq!(
            step(json!({"type":"commandExecution","command":"cargo test"})).as_deref(),
            Some("Running cargo test")
        );
        assert_eq!(
            step(json!({"type":"mcpToolCall","server":"ryn","tool":"ryn_files"})).as_deref(),
            Some("Using ryn_files")
        );
        assert_eq!(
            step(json!({"type":"webSearch","query":"gtk clamp"})).as_deref(),
            Some("Searching for gtk clamp")
        );
        assert_eq!(step(json!({"type":"agentMessage","text":"hi"})), None);
        assert_eq!(step(json!({"type":"reasoning"})), None);
    }

    fn fixture(kind: Profile, script: &str, message: &str) -> Output {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("agent");
        std::fs::write(&path, script).unwrap();
        let mut agent = Agent::from(kind);
        agent.options.model = "chosen".into();
        agent.options.reasoning = "high".into();
        agent.custom = Some(Config {
            executable: "/bin/sh".into(),
            arguments: shell_words::quote(path.to_str().unwrap()).into_owned(),
            ..Default::default()
        });
        let (tx, rx) = async_channel::bounded(4);
        let turn = Turn {
            agent,
            main: true,
            events: Events(tx),
            folder: temp.path().into(),
            config: temp.path().into(),
            workspace: Default::default(),
            instructions: "fixture instructions".into(),
            message: message.into(),
            command: skills::Request::parse(message, kind, None),
            context: "saved notes".into(),
            history: vec![],
            tools: vec![],
            limits: Default::default(),
            remote: "prior".into(),
        };
        run(async {
            let listener = tokio::spawn(async move {
                while let Ok(event) = rx.recv().await {
                    if let Event::Approval(_, reply) = event {
                        reply.send(false).unwrap();
                    }
                }
            });
            let result = complete(turn).await;
            listener.await.unwrap();
            result
        })
        .unwrap()
    }

    #[test]
    fn terminal_model_and_effort_are_optional() {
        for kind in [Profile::Codex, Profile::Claude] {
            let mut launch = Launch {
                argv: vec![],
                environment: Default::default(),
            };
            let mut agent = Agent::from(kind);
            terminal(&mut launch, &agent, "");
            assert!(launch.argv.is_empty());
            agent.options.model = "chosen".into();
            agent.options.reasoning = "high".into();
            terminal(&mut launch, &agent, "");
            let expected = if kind == Profile::Codex {
                [
                    "--model",
                    "chosen",
                    "-c",
                    r#"model_reasoning_effort="high""#,
                ]
            } else {
                ["--model", "chosen", "--effort", "high"]
            };
            assert_eq!(launch.argv, expected);
        }
    }

    #[test]
    fn codex_resumes_and_relays_approval_decisions() {
        let out = fixture(
            Profile::Codex,
            r#"
            set -eu
            test "$1" = app-server
            read -r init
            echo '{"id":1,"result":{}}'
            read -r initialized
            read -r start
            case "$start" in *thread/resume*'fixture instructions'*prior*) ;; *) exit 2;; esac
            case "$start" in *'"model":"chosen"'*) ;; *) exit 2;; esac
            echo '{"id":2,"result":{"thread":{"id":"prior"}}}'
            read -r input
            case "$input" in *'"effort":"high"'*) ;; *) exit 2;; esac
            echo '{"id":42,"method":"item/commandExecution/requestApproval","params":{"command":"test"}}'
            read -r reply
            case "$reply" in *decline*) ;; *) exit 3;; esac
            echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","text":"finished"}}}'
            echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'
        "#,
            "hello",
        );
        assert_eq!(out.remote, "prior");
        assert_eq!(out.text, "finished");
    }

    #[test]
    fn claude_keeps_session_and_replies_to_control_requests() {
        let out = fixture(
            Profile::Claude,
            r#"
            set -eu
            case "$*" in *--append-system-prompt*'fixture instructions'*'--model chosen --effort high'*'--resume prior'*--mcp-config*) ;; *) exit 2;; esac
            read -r input
            echo '{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Write"}}'
            read -r reply
            case "$reply" in *deny*) ;; *) exit 3;; esac
            echo '{"type":"result","result":"done","is_error":false,"session_id":"prior","usage":{"input_tokens":20,"output_tokens":2}}'
        "#,
            "hello",
        );
        assert_eq!(out.tokens, 22);
        assert_eq!(out.text, "done");
    }

    #[test]
    fn codex_sends_the_enabled_skill_path_and_marker() {
        fixture(
            Profile::Codex,
            r#"
        set -eu
        read -r init
        echo '{"id":1,"result":{}}'
        read -r initialized
        read -r start
        case "$start" in
          *skills/list*cwds*) echo '{"id":2,"result":{"data":[{"skills":[{"name":"review","path":"/off","enabled":false},{"name":"review","path":"/active/SKILL.md","enabled":true}]}]}}'; exit 0;;
        esac
        echo '{"id":2,"result":{"thread":{"id":"prior"}}}'
        read -r input
        case "$input" in *'$review some files'*'"path":"/active/SKILL.md","type":"skill"'*) ;; *) exit 3;; esac
        echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","text":"finished"}}}'
        echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'
        "#,
            "/review some files",
        );
    }

    #[test]
    fn claude_command_is_the_last_text_block() {
        fixture(
            Profile::Claude,
            r#"
        set -eu
        read -r input
        case "$input" in
          *control_request*) echo '{"type":"control_response","response":{"request_id":"ryn","response":{"commands":[{"name":"test:review","source":"project"}]}}}'; exit 0;;
          *'"text":"saved notes"'*'"text":"/test:review some files"'*) ;;
          *) exit 2;;
        esac
        echo '{"type":"result","result":"done","session_id":"prior"}'
        "#,
            "/test:review some files",
        );
    }
}

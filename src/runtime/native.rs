use super::{Event, Events, Output, Turn, mcp::Servers, models::Limits};
use crate::{
    credentials,
    workspace::{Provider, Result},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}
fn auth(p: &Provider) -> Result<String> {
    p.validate()?;
    if p.secret.is_empty() {
        Ok(String::new())
    } else {
        credentials::lookup(&p.secret)
    }
}
pub fn probe(p: &Provider, model: &str) -> Result<()> {
    let key = auth(p)?;
    super::run(async {
        let url = format!("{}/chat/completions", p.url.trim_end_matches('/'));
        let payload = json!({
            "model": model,
            "stream":false,
            "messages":[
                {"role":"system","content":"Your sole task is to call ryn_test with code purple."},
                {"role":"user","content":"Run the compatibility check."}
            ],
            "tools":[{"type":"function","function":{
                "name":"ryn_test","description":"Test a supplied code.",
                "parameters":{"type":"object","properties":{"code":{"type":"string"}},"required":["code"]}
            }}]
        });
        let data = signed(client()?.post(url), &key)
            .json(&payload)
            .timeout(Duration::from_secs(90))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?
            .json::<Value>()
            .await
            .map_err(|e| e.to_string())?;
        let mut response = Response::default();
        response.add(data)?;
        let function = response
            .calls
            .get(&0)
            .map(|call| &call["function"])
            .ok_or("No tool call received. Check this model’s chat template.")?;
        let args: Value = serde_json::from_str(function["arguments"].as_str().unwrap_or_default())
            .map_err(|_| "Invalid tool arguments.")?;
        if function["name"] != "ryn_test" || args["code"] != "purple" {
            return Err("The tool call did not match the system instructions.".into());
        }
        Ok(())
    })
}
fn signed(req: reqwest::RequestBuilder, secret: &str) -> reqwest::RequestBuilder {
    if secret.is_empty() {
        req
    } else {
        req.bearer_auth(secret)
    }
}
pub fn catalog(p: &Provider) -> Result<super::models::Catalog> {
    let key = auth(p)?;
    super::run(async {
        let url = format!("{}/models", p.url.trim_end_matches('/'));
        let v = signed(client()?.get(url), &key)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?
            .json::<Value>()
            .await
            .map_err(|e| e.to_string())?;
        super::models::Catalog::parse(crate::profile::Profile::Native, &v["data"])
    })
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

/// Separates reasoning that some local models write inline before their
/// answer as `<think>…</think>` (DeepSeek-R1 and Qwen3 chat templates),
/// including tags that arrive split across stream chunks.
#[derive(Default)]
struct Split {
    pending: String,
    inside: bool,
    answered: bool,
}
impl Split {
    /// Returns the answer and reasoning text in the next piece of content.
    fn push(&mut self, piece: &str) -> (String, String) {
        self.pending.push_str(piece);
        let (mut answer, mut reasoning) = (String::new(), String::new());
        loop {
            if self.inside {
                if let Some(i) = self.pending.find(CLOSE) {
                    reasoning.push_str(&self.pending[..i]);
                    self.pending.drain(..i + CLOSE.len());
                    self.inside = false;
                    continue;
                }
                let keep = partial(&self.pending, CLOSE);
                let end = self.pending.len() - keep;
                reasoning.extend(self.pending.drain(..end));
                break;
            }
            if self.answered {
                answer.push_str(&std::mem::take(&mut self.pending));
                break;
            }
            let text = self.pending.trim_start();
            if text.is_empty() || OPEN.starts_with(text) {
                break;
            }
            if let Some(rest) = text.strip_prefix(OPEN) {
                self.pending = rest.to_owned();
                self.inside = true;
                continue;
            }
            self.answered = true;
            answer.push_str(text);
            self.pending.clear();
            break;
        }
        (answer, reasoning)
    }
    /// Releases whatever is still held back at the end of a response.
    fn finish(&mut self) -> (String, String) {
        let rest = std::mem::take(&mut self.pending);
        if self.inside {
            (String::new(), rest)
        } else {
            (rest.trim_start().to_owned(), String::new())
        }
    }
}

/// The length of the longest end of `text` that could begin `tag`.
fn partial(text: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|&n| text.ends_with(&tag[..n]))
        .unwrap_or(0)
}

#[derive(Default)]
struct Response {
    text: String,
    reasoning: String,
    split: Split,
    calls: BTreeMap<u64, Value>,
    tokens: u64,
    prompt: Option<u64>,
    finished: bool,
}
impl Response {
    /// Adds one chunk and returns the answer and reasoning text it carried.
    fn add(&mut self, chunk: Value) -> Result<(String, String)> {
        if let Some(e) = chunk.get("error").filter(|e| !e.is_null()) {
            return Err(format!("Provider error ({e})"));
        }
        if let Some(n) = chunk["usage"]["total_tokens"].as_u64() {
            self.tokens = n
        }
        if let Some(n) = chunk["usage"]["prompt_tokens"].as_u64() {
            self.prompt = Some(n)
        }
        let c = &chunk["choices"][0];
        if matches!(
            c["finish_reason"].as_str(),
            Some("length" | "content_filter")
        ) {
            return Err(format!(
                "Provider stopped early ({}). No partial tool calls were executed.",
                c["finish_reason"]
            ));
        }
        if !c["finish_reason"].is_null() {
            self.finished = true
        }
        let msg = c.get("delta").unwrap_or(&c["message"]);
        let (text, mut thinking) = self.split.push(msg["content"].as_str().unwrap_or_default());
        // llama.cpp, vLLM and DeepSeek send `reasoning_content`; OpenRouter
        // and Ollama send `reasoning`.
        for key in ["reasoning_content", "reasoning"] {
            if let Some(part) = msg[key].as_str() {
                thinking.insert_str(0, part);
                break;
            }
        }
        if self.finished {
            let (rest, more) = self.split.finish();
            thinking.push_str(&more);
            return self.keep(text + &rest, thinking, msg);
        }
        self.keep(text, thinking, msg)
    }
    fn keep(&mut self, text: String, thinking: String, msg: &Value) -> Result<(String, String)> {
        self.text.push_str(&text);
        self.reasoning.push_str(&thinking);
        if let Some(calls) = msg["tool_calls"].as_array() {
            for (i, part) in calls.iter().enumerate() {
                let index = part["index"].as_u64().unwrap_or(i as u64);
                if index >= 32 {
                    return Err("Too many tool calls.".into());
                }
                let full=self.calls.entry(index).or_insert_with(||json!({"id":format!("call_{index}"),"type":"function","function":{"name":"","arguments":""}}));
                if let Some(id) = part["id"].as_str().filter(|s| !s.is_empty()) {
                    full["id"] = id.into()
                }
                for key in ["name", "arguments"] {
                    let value = &part["function"][key];
                    if value.is_object() {
                        full["function"][key] = value.to_string().into()
                    } else if let Some(piece) = value.as_str()
                        && let Value::String(field) = &mut full["function"][key]
                    {
                        field.push_str(piece);
                    }
                }
            }
        }
        Ok((text, thinking))
    }
}
async fn parse(mut r: reqwest::Response, events: &Events) -> Result<Response> {
    let sse = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    let mut out = Response::default();
    let mut data = Vec::new();
    let mut size = 0;
    while let Some(chunk) = r.chunk().await.map_err(|e| e.to_string())? {
        size += chunk.len();
        if size > 16 * 1024 * 1024 {
            return Err("Response exceeded 16 MiB.".into());
        }
        data.extend_from_slice(&chunk);
        if !sse {
            continue;
        }
        while let Some(n) = data.iter().position(|b| *b == b'\n') {
            let line = String::from_utf8(data.drain(..=n).collect()).map_err(|e| e.to_string())?;
            let Some(raw) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if raw == "[DONE]" {
                let (text, thinking) = out.split.finish();
                out.text.push_str(&text);
                send(events, text, thinking).await?;
                return Ok(out);
            }
            let (text, thinking) =
                out.add(serde_json::from_str(raw).map_err(|e| e.to_string())?)?;
            send(events, text, thinking).await?;
        }
    }
    if !sse {
        let (_, thinking) = out.add(
            serde_json::from_slice(&data)
                .map_err(|e| format!("Invalid provider response ({e})"))?,
        )?;
        send(events, String::new(), thinking).await?;
    } else if !out.finished {
        return Err("Incomplete stream.".into());
    }
    Ok(out)
}

/// Assumed context window when the provider reports none.
const FALLBACK_WINDOW: u64 = 32_768;
/// Like Anthropic's context editing (`clear_tool_uses`), older tool results
/// are cleared once the prompt nears the window and the latest three stay.
const KEEP_RESULTS: usize = 3;
const CLEARED: &str =
    "[Older tool result cleared to save context. Call the tool again if you still need it.]";
/// Like LangChain's `early_stopping_method="generate"`, hitting a limit ends
/// with one more request that answers instead of an error.
const WRAP_UP: &str = "[Ryn] This turn has reached its tool limit. Do not call any more tools. Answer now from what you have gathered so far, and briefly say what you could not check.";
/// About 25,000 tokens, Claude Code's largest single tool result.
const RESULT_CHARS: usize = 100_000;

/// Tracks the prompt against the model's window in tokens, estimated from
/// characters and recalibrated from the provider's reported usage.
struct Budget {
    prompt: u64,
    chars_per_token: f64,
}
impl Budget {
    fn new(limits: Limits, output: u32) -> Self {
        let context = limits.context.map(u64::from);
        let reserve = match output {
            0 => context.map_or(4096, |c| (c / 8).min(8192)),
            n => u64::from(n),
        };
        let window = context.unwrap_or(FALLBACK_WINDOW).saturating_sub(reserve);
        let prompt = limits
            .input
            .map_or(window, |input| u64::from(input).min(window.max(1)));
        Self {
            prompt: prompt.max(1024),
            chars_per_token: 4.,
        }
    }
    fn tokens(&self, chars: usize) -> u64 {
        (chars as f64 / self.chars_per_token).ceil() as u64
    }
    fn full(&self, chars: usize) -> bool {
        self.tokens(chars) > self.prompt
    }
    fn nearly_full(&self, chars: usize) -> bool {
        self.tokens(chars) > self.prompt * 4 / 5
    }
    fn calibrate(&mut self, chars: usize, tokens: Option<u64>) {
        if let Some(tokens) = tokens.filter(|&t| t > 0) {
            self.chars_per_token = (chars as f64 / tokens as f64).clamp(1., 8.);
        }
    }
    /// The most characters one tool result may take: a quarter of the window.
    fn result_chars(&self) -> usize {
        ((self.prompt / 4) as f64 * self.chars_per_token).min(RESULT_CHARS as f64) as usize
    }
}

fn size(messages: &[Value], tools: &[Value]) -> usize {
    json!(messages).to_string().len() + json!(tools).to_string().len()
}

/// Clears all but the latest `keep` tool results; true if any changed.
fn clear_results(messages: &mut [Value], keep: usize) -> bool {
    let results = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m["role"] == "tool" && m["content"] != CLEARED)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let Some(old) = results.len().checked_sub(keep).filter(|&n| n > 0) else {
        return false;
    };
    for &i in &results[..old] {
        messages[i]["content"] = CLEARED.into();
    }
    true
}

/// Keeps the start and end of a long result, as Codex does for command
/// output, and says how much was left out.
fn truncate(text: &str, max: usize) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_owned();
    }
    let half = max / 2;
    let head = text.chars().take(half).collect::<String>();
    let tail = text.chars().skip(total - half).collect::<String>();
    format!(
        "{head}\n[... {} of {total} characters omitted ...]\n{tail}",
        total - 2 * half
    )
}

/// Names a tool step for the thinking chain, with what it acts on.
fn step(name: &str, args: Option<&Value>) -> String {
    let target = args.and_then(|args| {
        ["path", "query", "chat", "project"]
            .iter()
            .find_map(|key| args[*key].as_str().filter(|s| !s.trim().is_empty()))
    });
    match target {
        Some(target) => format!("Using {name} · {}", truncate(target.trim(), 80)),
        None => format!("Using {name}"),
    }
}

async fn send(events: &Events, text: String, thinking: String) -> Result<()> {
    if !thinking.is_empty() {
        events.send(Event::Thinking(thinking)).await?
    }
    if !text.is_empty() {
        events.send(Event::Delta(text)).await?
    }
    Ok(())
}

pub async fn complete(mut turn: Turn) -> Result<Output> {
    turn.resolve_command().await?;
    let opts = &turn.agent.options;
    let provider = turn
        .workspace
        .providers
        .get(&opts.provider)
        .ok_or("Choose a provider in Agent profiles.")?;
    let key = auth(provider)?;
    let url = format!("{}/chat/completions", provider.url.trim_end_matches('/'));
    let http = client()?;
    let mut servers = Servers::start(&turn).await?;
    let tools=servers.tools.iter().map(|t|json!({
        "type":"function",
        "function":{"name":t["name"],"description":t["description"],"parameters":t["inputSchema"]}
    })).collect::<Vec<_>>();
    let mut messages = vec![json!({"role":"system","content":turn.instructions})];
    messages.extend(turn.history.clone());
    if !turn.context.is_empty() {
        turn.message = format!("{}\n\nCurrent request\n{}", turn.context, turn.message);
    }
    messages.push(json!({"role":"user","content":turn.message}));
    let mut output = Output::default();
    let mut budget = Budget::new(turn.limits, opts.output);
    let mut wrapping = false;
    for round in 0..=turn.workspace.rounds {
        let mut chars = size(&messages, &tools);
        if budget.nearly_full(chars) && clear_results(&mut messages, KEEP_RESULTS) {
            chars = size(&messages, &tools);
        }
        if round > 0 && !wrapping && (round == turn.workspace.rounds || budget.full(chars)) {
            if budget.full(chars) {
                clear_results(&mut messages, 0);
            }
            messages.push(json!({"role":"user","content":WRAP_UP}));
            wrapping = true;
            chars = size(&messages, &tools);
        }
        let mut req = json!({"messages":messages,"model":opts.model,"stream":opts.stream});
        if !tools.is_empty() {
            req["tools"] = json!(tools);
            if wrapping {
                req["tool_choice"] = "none".into()
            }
        }
        if opts.output != 0 {
            req["max_tokens"] = opts.output.into()
        }
        if !opts.reasoning.is_empty() {
            req["reasoning_effort"] = opts.reasoning.clone().into()
        }
        if let Ok(v) = opts.temperature.parse::<f64>() {
            req["temperature"] = v.into()
        }
        let r = signed(http.post(&url), &key)
            .json(&req)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!(
                "Provider returned HTTP {}. Check model, authentication, tool support and generation settings.",
                r.status()
            ));
        }
        let response = parse(r, &turn.events).await?;
        output.tokens += response.tokens;
        budget.calibrate(chars, response.prompt);
        if response.calls.is_empty() || wrapping {
            if response.text.is_empty() {
                return Err(if wrapping {
                    "The model reached the tool limit and returned no answer.".into()
                } else {
                    "The model returned an empty message.".into()
                });
            }
            output.text = response.text;
            return Ok(output);
        }
        let calls = response.calls.into_values().collect::<Vec<_>>();
        let limit = budget.result_chars();
        messages.push(json!({"role":"assistant","content":response.text,"tool_calls":calls}));
        for call in calls {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            let args = serde_json::from_str::<Value>(
                call["function"]["arguments"].as_str().unwrap_or_default(),
            );
            turn.events
                .send(Event::Progress(step(name, args.as_ref().ok())))
                .await?;
            let result = match args {
                Ok(args) => servers.call(&turn, name, args).await,
                Err(_) => Err("Invalid JSON arguments".into()),
            };
            let value = result.unwrap_or_else(|e| json!({"error":e}));
            let text = match value.as_str() {
                Some(text) => truncate(text, limit),
                None => truncate(&value.to_string(), limit),
            };
            messages.push(json!({"role":"tool","tool_call_id":call["id"],"content":text}));
        }
    }
    Err("Tool round limit reached.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_uses_the_reported_window_and_reported_usage() {
        let limits = |context, input| Limits {
            context,
            input,
            output: None,
        };
        assert_eq!(
            Budget::new(limits(Some(128_000), None), 0).prompt,
            128_000 - 8192
        );
        assert_eq!(Budget::new(limits(Some(8192), None), 0).prompt, 8192 - 1024);
        assert_eq!(
            Budget::new(limits(Some(8192), None), 2000).prompt,
            8192 - 2000
        );
        assert_eq!(
            Budget::new(limits(Some(200_000), Some(50_000)), 0).prompt,
            50_000
        );
        assert_eq!(
            Budget::new(Limits::default(), 0).prompt,
            FALLBACK_WINDOW - 4096
        );
        let mut budget = Budget::new(limits(Some(8192), None), 0);
        assert!(!budget.full(7168 * 4) && budget.full(7169 * 4));
        budget.calibrate(30_000, Some(10_000));
        assert_eq!(budget.tokens(30_000), 10_000);
        assert_eq!(budget.result_chars(), 1792 * 3);
        assert_eq!(
            Budget::new(limits(Some(1_000_000), None), 0).result_chars(),
            RESULT_CHARS
        );
    }

    #[test]
    fn clearing_keeps_the_latest_results() {
        let tool = |n: u32| json!({"role":"tool","tool_call_id":n.to_string(),"content":format!("result {n}")});
        let mut messages = vec![json!({"role":"user","content":"hi"})];
        messages.extend((1..=5).map(tool));
        assert!(clear_results(&mut messages, KEEP_RESULTS));
        let contents = messages
            .iter()
            .map(|m| m["content"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            contents,
            ["hi", CLEARED, CLEARED, "result 3", "result 4", "result 5"]
        );
        assert!(!clear_results(&mut messages, KEEP_RESULTS));
        assert!(clear_results(&mut messages, 0));
        assert!(messages[1..].iter().all(|m| m["content"] == CLEARED));
    }

    #[test]
    fn inline_think_tags_become_reasoning_even_when_split() {
        let run = |pieces: &[&str]| {
            let mut split = Split::default();
            let (mut answer, mut reasoning) = (String::new(), String::new());
            for piece in pieces {
                let (a, r) = split.push(piece);
                answer += &a;
                reasoning += &r;
            }
            let (a, r) = split.finish();
            (answer + &a, reasoning + &r)
        };
        let expected = ("Hello!".to_owned(), "Plan the reply.".to_owned());
        assert_eq!(run(&["<think>Plan the reply.</think>\n\nHello!"]), expected);
        assert_eq!(
            run(&[
                "\n<th",
                "ink>Plan ",
                "the reply.</th",
                "ink>",
                "\n\nHel",
                "lo!"
            ]),
            expected
        );
        assert_eq!(
            run(&["No tags here."]),
            ("No tags here.".into(), String::new())
        );
        assert_eq!(
            run(&["Use <think> in HTML."]),
            ("Use <think> in HTML.".into(), String::new())
        );
        assert_eq!(run(&["<think>cut off"]), (String::new(), "cut off".into()));
        assert_eq!(run(&["<", "b>bold"]), ("<b>bold".into(), String::new()));
    }

    #[test]
    fn reasoning_fields_are_kept_apart_from_the_answer() {
        let mut r = Response::default();
        let (text, thinking) = r
            .add(json!({"choices":[{"delta":{"reasoning_content":"Check files. "}}]}))
            .unwrap();
        assert_eq!((text.as_str(), thinking.as_str()), ("", "Check files. "));
        r.add(json!({"choices":[{"delta":{"reasoning":"Then answer.","content":"Done"}}]}))
            .unwrap();
        r.add(json!({"choices":[{"delta":{},"finish_reason":"stop"}]}))
            .unwrap();
        assert_eq!(r.text, "Done");
        assert_eq!(r.reasoning, "Check files. Then answer.");
        let mut whole = Response::default();
        whole
            .add(json!({"choices":[{"message":{"content":"<think>Hmm.</think>Hi"},"finish_reason":"stop"}]}))
            .unwrap();
        assert_eq!(
            (whole.text.as_str(), whole.reasoning.as_str()),
            ("Hi", "Hmm.")
        );
        assert_eq!(
            step("ryn_files", Some(&json!({"path":"README.md"}))),
            "Using ryn_files · README.md"
        );
        assert_eq!(step("ryn_chats", None), "Using ryn_chats");
    }

    #[test]
    fn long_results_keep_their_start_and_end() {
        assert_eq!(truncate("short", 10), "short");
        let text = format!("{}{}", "a".repeat(600), "z".repeat(600));
        let cut = truncate(&text, 200);
        assert!(cut.starts_with(&"a".repeat(100)) && cut.ends_with(&"z".repeat(100)));
        assert!(cut.contains("[... 1000 of 1200 characters omitted ...]"));
    }

    #[test]
    fn reaching_a_limit_ends_with_an_answer_instead_of_an_error() {
        use std::io::{BufRead, BufReader, Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.local_addr().unwrap());
        let requests = std::thread::spawn(move || {
            let mut seen: Vec<Value> = vec![];
            loop {
                let (mut conn, _) = server.accept().unwrap();
                let mut reader = BufReader::new(&mut conn);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") {
                        len = v.trim().parse().unwrap()
                    }
                }
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let req: Value = serde_json::from_slice(&body).unwrap();
                let done = req["tool_choice"] == "none";
                let reply = if done {
                    json!({"choices":[{"message":{"content":"Here is what I found."},"finish_reason":"stop"}]})
                } else {
                    let n = seen.len();
                    json!({"choices":[{"message":{"content":"","tool_calls":[{"id":format!("call{n}"),"function":{"name":"ryn_files","arguments":"{\"path\":\"README.md\"}"}}]},"finish_reason":"tool_calls"}]})
                }
                .to_string();
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
                seen.push(req);
                if done {
                    return seen;
                }
            }
        });
        let mut agent = crate::profile::Agent::from(crate::profile::Profile::Native);
        agent.options.provider = "local".into();
        agent.options.model = "m".into();
        agent.options.stream = false;
        let mut workspace = crate::workspace::Workspace::default();
        workspace.providers.insert(
            "local".into(),
            Provider {
                name: "Local".into(),
                url,
                secret: String::new(),
            },
        );
        let rounds = workspace.rounds;
        let temp = tempfile::tempdir().unwrap();
        let (tx, rx) = async_channel::bounded(16);
        let turn = Turn {
            agent,
            workspace,
            folder: temp.path().into(),
            config: temp.path().into(),
            main: false,
            instructions: "Be helpful.".into(),
            history: vec![],
            remote: String::new(),
            message: "Tell me about this repo".into(),
            context: String::new(),
            command: None,
            tools: vec![
                json!({"name":"ryn_files","description":"Read a file.","inputSchema":{"type":"object","properties":{"path":{"type":"string"}}}}),
            ],
            limits: Limits {
                context: Some(8192),
                ..Default::default()
            },
            events: Events(tx),
        };
        let output = super::super::run(async {
            tokio::spawn(async move {
                while let Ok(event) = rx.recv().await {
                    if let Event::Call(_, _, reply) = event {
                        let _ = reply.send(Ok(json!("x".repeat(20_000))));
                    }
                }
            });
            complete(turn).await
        })
        .unwrap();
        assert_eq!(output.text, "Here is what I found.");
        let seen = requests.join().unwrap();
        assert_eq!(seen.len(), rounds + 1);
        let last = seen.last().unwrap()["messages"].as_array().unwrap();
        assert_eq!(last.last().unwrap()["content"], WRAP_UP);
        let results = last
            .iter()
            .filter(|m| m["role"] == "tool")
            .collect::<Vec<_>>();
        assert_eq!(results.len(), rounds);
        let kept = results.iter().filter(|m| m["content"] != CLEARED).count();
        assert!((1..=KEEP_RESULTS).contains(&kept), "kept {kept}");
        assert!(
            results
                .iter()
                .all(|m| m["content"].as_str().unwrap().len() < 20_000)
        );
        for req in &seen {
            assert!(json!(req["messages"]).to_string().len() / 4 < 8192);
        }
    }

    #[test]
    fn incomplete_tool_requests_are_never_executed() {
        let mut response = Response::default();
        assert!(response.add(json!({"choices":[{"finish_reason":"length","message":{"tool_calls":[{"function":{"name":"ryn_write","arguments":"{}"}}]}}]})).is_err());
        assert!(response.calls.is_empty());
    }

    #[test]
    fn parses_nonstreaming_and_fragmented_tools() {
        let mut r = Response::default();
        r.add(json!({"choices":[{"message":{"tool_calls":[{"function":{"name":"test","arguments":{"ok":true}}}]}}]})).unwrap();
        assert_eq!(r.calls[&0]["function"]["arguments"], r#"{"ok":true}"#);
        let mut stream = Response::default();
        for (index, part) in [(0, "{"), (1, "[]"), (0, "}")] {
            stream.add(json!({"choices":[{"delta":{"tool_calls":[{"index":index,"function":{"arguments":part}}]}}]})).unwrap();
        }
        assert_eq!(stream.calls[&0]["function"]["arguments"], "{}");
        assert_eq!(stream.calls[&1]["function"]["arguments"], "[]");
    }
}

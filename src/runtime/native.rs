use super::{Event, Events, Output, Turn, mcp::Servers};
use crate::{
    credentials,
    memory::clip,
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
pub fn models(p: &Provider) -> Result<Vec<String>> {
    Ok(catalog(p)?
        .models
        .into_iter()
        .map(|model| model.id)
        .collect())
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

#[derive(Default)]
struct Response {
    text: String,
    calls: BTreeMap<u64, Value>,
    tokens: u64,
    finished: bool,
}
impl Response {
    fn add(&mut self, chunk: Value) -> Result<String> {
        if let Some(e) = chunk.get("error").filter(|e| !e.is_null()) {
            return Err(format!("Provider error ({e})"));
        }
        if let Some(n) = chunk["usage"]["total_tokens"].as_u64() {
            self.tokens = n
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
        let text = msg["content"].as_str().unwrap_or_default();
        self.text.push_str(text);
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
        Ok(text.to_owned())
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
                return Ok(out);
            }
            let delta = out.add(serde_json::from_str(raw).map_err(|e| e.to_string())?)?;
            if !delta.is_empty() {
                events.send(Event::Delta(delta)).await?
            }
        }
    }
    if !sse {
        out.add(
            serde_json::from_slice(&data)
                .map_err(|e| format!("Invalid provider response ({e})"))?,
        )?;
    } else if !out.finished {
        return Err("Incomplete stream.".into());
    }
    Ok(out)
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
    let mut remaining = turn.workspace.recent.max(12000);
    for i in 0..=turn.workspace.rounds {
        let mut req = json!({"messages":messages,"model":opts.model,"stream":opts.stream});
        if !tools.is_empty() {
            req["tools"] = json!(tools)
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
        if response.calls.is_empty() {
            if response.text.is_empty() {
                return Err("The model returned an empty message.".into());
            }
            output.text = response.text;
            return Ok(output);
        }
        if i == turn.workspace.rounds {
            break;
        }
        let calls = response.calls.into_values().collect::<Vec<_>>();
        let request_size = calls.iter().map(|c| c.to_string().len()).sum::<usize>();
        remaining = remaining
            .checked_sub(request_size + response.text.len() + calls.len() * 100)
            .ok_or("Tool context budget exhausted. Send a follow-up to continue.")?;
        let per_call = (remaining / calls.len()).min(12000);
        messages.push(json!({"role":"assistant","content":response.text,"tool_calls":calls}));
        for call in calls {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            turn.events
                .send(Event::Progress(format!("Using {name}…")))
                .await?;
            let result = match serde_json::from_str(
                call["function"]["arguments"].as_str().unwrap_or_default(),
            ) {
                Ok(args) => servers.call(&turn, name, args).await,
                Err(_) => Err("Invalid JSON arguments".into()),
            };
            let text = clip(
                &result.unwrap_or_else(|e| json!({"error":e})).to_string(),
                per_call,
            );
            remaining = remaining.saturating_sub(text.chars().count());
            messages.push(json!({"role":"tool","tool_call_id":call["id"],"content":text}));
        }
    }
    Err("Tool round limit reached.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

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

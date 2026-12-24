use super::{cli, native, run};
use crate::{
    profile::{Agent, Profile},
    workspace::{Provider, Result},
};
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Default)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub default_model: String,
    pub default_effort: String,
    /// The approval mode the CLI uses when Ryn sets none, if it says.
    pub default_mode: String,
}

pub struct Model {
    pub id: String,
    pub resolved: String,
    pub efforts: Option<Vec<String>>,
    pub default_effort: String,
    pub limits: Limits,
    /// Whether Claude's auto approval mode works with this model.
    pub auto_mode: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub context: Option<u32>,
    pub input: Option<u32>,
    pub output: Option<u32>,
}

impl Limits {
    fn parse(item: &Value) -> Self {
        let tokens = |value: &Value| {
            let n = value
                .as_u64()
                .or_else(|| value.as_str()?.trim().parse().ok())?;
            u32::try_from(n).ok().filter(|&n| n > 0)
        };
        let limit = |keys: &[&str], short: &str| {
            [
                item,
                &item["top_provider"],
                &item["model_info"],
                &item["metadata"],
                &item["limits"],
                &item["meta"],
            ]
            .into_iter()
            .find_map(|source| keys.iter().find_map(|key| tokens(&source[*key])))
            .or_else(|| tokens(&item["limit"][short]))
        };
        Self {
            context: limit(
                &[
                    "loaded_context_length",
                    "max_model_len",
                    "n_ctx",
                    "context_length",
                    "context_window",
                    "max_context_length",
                    "max_context_window",
                    "max_context_tokens",
                    "context_window_tokens",
                ],
                "context",
            ),
            input: limit(&["max_input_tokens", "max_prompt_tokens"], "input"),
            output: limit(&["max_output_tokens", "max_completion_tokens"], "output"),
        }
    }

    pub fn summary(&self) -> String {
        [
            ("context", self.context),
            ("max input", self.input),
            ("max output", self.output),
        ]
        .into_iter()
        .filter_map(|(label, value)| {
            let mut digits = value?.to_string();
            let mut index = digits.len();
            while index > 3 {
                index -= 3;
                digits.insert(index, ',');
            }
            Some(format!("{digits} {label} tokens"))
        })
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .filter(|s| !s.contains(char::is_control))
        .unwrap_or_default()
}

impl Catalog {
    pub fn lookup(&self, id: &str) -> Option<&Model> {
        let id = if id.is_empty() {
            &self.default_model
        } else {
            id
        };
        self.models.iter().find(|m| m.id == id).or_else(|| {
            self.models
                .iter()
                .find(|m| !id.is_empty() && m.resolved == id)
        })
    }

    pub fn effort_for(&self, model: &str) -> &str {
        let Some(model) = self.lookup(model) else {
            return &self.default_effort;
        };
        if self.default_effort.is_empty()
            || model
                .efforts
                .as_ref()
                .is_some_and(|levels| !levels.contains(&self.default_effort))
        {
            &model.default_effort
        } else {
            &self.default_effort
        }
    }

    pub fn parse(kind: Profile, entries: &Value) -> Result<Self> {
        let mut catalog = Self::default();
        for item in entries.as_array().ok_or("Expected a model list.")? {
            let (id, levels, default) = match kind {
                Profile::Codex => {
                    if item["hidden"] == true {
                        continue;
                    }
                    (
                        text(&item["model"]),
                        &item["supportedReasoningEfforts"],
                        item["isDefault"] == true,
                    )
                }
                Profile::Claude => (
                    text(&item["value"]),
                    &item["supportedEffortLevels"],
                    item["value"] == "default",
                ),
                _ => (
                    text(&item["id"]),
                    &item["supported_reasoning_efforts"],
                    false,
                ),
            };
            if id.is_empty() {
                continue;
            }
            if default {
                catalog.default_model = id.into();
            }
            let efforts =
                if item["supportsEffort"] == false || item["supports_reasoning_effort"] == false {
                    Some(vec![])
                } else {
                    levels.as_array().map(|items| {
                        items
                            .iter()
                            .filter_map(|v| {
                                let level = text(v.get("reasoningEffort").unwrap_or(v));
                                (!level.is_empty()).then(|| level.to_owned())
                            })
                            .collect()
                    })
                };
            catalog.models.push(Model {
                id: id.into(),
                resolved: text(&item["resolvedModel"]).into(),
                efforts,
                default_effort: text(&item["defaultReasoningEffort"]).into(),
                limits: if kind == Profile::Native {
                    Limits::parse(item)
                } else {
                    Limits::default()
                },
                auto_mode: kind != Profile::Claude || item["supportsAutoMode"] == true,
            });
        }
        Ok(catalog)
    }
}

pub fn discover(
    agent: &Agent,
    folder: &Path,
    provider: Option<&Provider>,
    main: bool,
) -> Result<Catalog> {
    if agent.kind == Profile::Native {
        return native::catalog(provider.ok_or("Check the profile’s provider.")?);
    }
    if main {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    run(async {
        tokio::time::timeout(Duration::from_secs(15), cli::models(agent, folder, main))
            .await
            .map_err(|_| "Model discovery timed out.")?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_token_limits_are_per_model_and_keep_input_separate() {
        let catalog = Catalog::parse(Profile::Native, &json!([
            {"id":"local","max_model_len":32768,"context_length":131072,"max_output_tokens":4096},
            {"id":"routed","context_length":"1000000","top_provider":{"max_completion_tokens":8192}},
            {"id":"input-only","model_info":{"max_input_tokens":512}},
            {"id":"nested","metadata":{"context_window":128000}},
            {"id":"lan","limit":{"context":204800,"output":204792}},
        ])).unwrap();
        let limits = |id| &catalog.lookup(id).unwrap().limits;
        assert_eq!(
            limits("local").summary(),
            "32,768 context tokens · 4,096 max output tokens"
        );
        assert_eq!(
            limits("routed").summary(),
            "1,000,000 context tokens · 8,192 max output tokens"
        );
        assert_eq!(limits("input-only").context, None);
        assert_eq!(limits("input-only").summary(), "512 max input tokens");
        assert_eq!(limits("nested").context, Some(128000));
        assert_eq!(
            limits("lan").summary(),
            "204,800 context tokens · 204,792 max output tokens"
        );
    }

    #[test]
    fn missing_or_invalid_limits_do_not_break_discovery() {
        let catalog = Catalog::parse(Profile::Native, &json!([
            {"id":"plain","object":"model","owned_by":"local"},
            {"id":"invalid","context_length":-1,"max_model_len":0,"max_input_tokens":"unknown","max_output_tokens":1.5},
            {"id":"ambiguous","max_tokens":100,"meta":{"n_ctx_train":131072}},
            {"id":"overflow","max_context_tokens":4294967296_u64,"max_completion_tokens":"0"}
        ])).unwrap();
        assert_eq!(catalog.models.len(), 4);
        assert!(
            catalog
                .models
                .iter()
                .all(|model| model.limits.summary().is_empty())
        );
    }

    #[test]
    fn model_specific_levels_and_defaults() {
        let codex = Catalog::parse(Profile::Codex, &json!([
            {"model":"hidden","hidden":true},
            {"model":"a","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"high"}],"defaultReasoningEffort":"high"},
            {"model":"b","supportedReasoningEfforts":[]}
        ])).unwrap();
        assert!(codex.lookup("hidden").is_none());
        assert_eq!(codex.effort_for(""), "high");
        assert_eq!(
            codex.lookup("").unwrap().efforts.as_ref().unwrap(),
            &["high"]
        );
        assert_eq!(codex.lookup("b").unwrap().efforts, Some(vec![]));
        let claude = Catalog::parse(Profile::Claude, &json!([
            {"value":"default","resolvedModel":"actual","supportedEffortLevels":["medium","max"]},
            {"value":"small","supportsEffort":false}
        ])).unwrap();
        assert_eq!(claude.lookup("").unwrap().resolved, "actual");
        assert_eq!(
            claude.lookup("actual").unwrap().efforts.as_ref().unwrap(),
            &["medium", "max"]
        );
        assert_eq!(claude.lookup("small").unwrap().efforts, Some(vec![]));
        let native = Catalog::parse(
            Profile::Native,
            &json!([{"id":"local"},{"id":"other","supported_reasoning_efforts":["low"]}]),
        )
        .unwrap();
        assert!(native.lookup("local").unwrap().efforts.is_none());
        assert_eq!(
            native.lookup("other").unwrap().efforts.as_ref().unwrap(),
            &["low"]
        );
    }
}

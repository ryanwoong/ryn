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
}

pub struct Model {
    pub id: String,
    pub resolved: String,
    pub efforts: Option<Vec<String>>,
    pub default_effort: String,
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

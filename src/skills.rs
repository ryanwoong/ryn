use crate::{
    profile::{Agent, Profile},
    runtime,
    workspace::Result,
};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub source: String,
    pub description: String,
    pub id: String,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub name: String,
    pub id: Option<String>,
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_:.".contains(c))
}

pub fn prefix(text: &str, kind: Profile) -> Option<&str> {
    text.strip_prefix('/').or_else(|| {
        if kind == Profile::Codex {
            text.strip_prefix('$')
                .filter(|s| !s.starts_with(|c: char| c.is_ascii_digit()))
        } else {
            None
        }
    })
}

impl Request {
    pub fn parse(text: &str, kind: Profile, selected: Option<&Skill>) -> Option<Self> {
        let name = prefix(text, kind)?.split(char::is_whitespace).next()?;
        valid_name(name).then(|| Self {
            name: name.into(),
            id: selected.filter(|s| s.name == name).map(|s| s.id.clone()),
        })
    }
    pub fn resolve(&self, skills: Vec<Skill>) -> Result<Skill> {
        let mut matches = skills
            .into_iter()
            .filter(|s| s.name == self.name && self.id.as_ref().is_none_or(|id| id == &s.id));
        let first = matches.next().ok_or_else(|| {
            format!(
                "Command /{} is unavailable. Type / to see current commands.",
                self.name
            )
        })?;
        if matches.next().is_some() {
            return Err(format!(
                "Multiple sources provide /{}. Choose one in the slash menu.",
                self.name
            ));
        }
        Ok(first)
    }
}

pub async fn list(agent: &Agent, folder: &Path, main: bool) -> Result<Vec<Skill>> {
    if main {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let mut skills = match agent.kind {
        Profile::Claude | Profile::Codex => tokio::time::timeout(
            std::time::Duration::from_secs(15),
            runtime::cli::discover(agent, folder, main),
        )
        .await
        .map_err(|_| "Command discovery timed out.")??,
        _ => vec![],
    };
    skills.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    skills.dedup_by(|a, b| a.id == b.id && a.name == b.name);
    Ok(skills)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_prefixes_and_collisions() {
        for text in ["$5.00", "/tmp/a", "say /review", "//review", "/ review"] {
            assert!(Request::parse(text, Profile::Codex, None).is_none());
        }
        assert!(Request::parse("$review", Profile::Claude, None).is_none());
        assert_eq!(
            Request::parse("/plugin:review args", Profile::Claude, None)
                .unwrap()
                .name,
            "plugin:review"
        );
        let one = Skill {
            name: "review".into(),
            source: "user".into(),
            id: "one".into(),
            description: String::new(),
        };
        let two = Skill {
            id: "two".into(),
            ..one.clone()
        };
        let choices = vec![one.clone(), two.clone()];
        assert!(
            Request::parse("/review", Profile::Codex, None)
                .unwrap()
                .resolve(choices.clone())
                .is_err()
        );
        let request = Request::parse("$review changes", Profile::Codex, Some(&two)).unwrap();
        assert_eq!(request.resolve(choices).unwrap(), two);
        assert!(request.resolve(vec![one]).is_err());
    }
}

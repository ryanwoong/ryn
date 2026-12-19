mod portable;
use crate::{
    profile::{Agent, Profile},
    runtime,
    workspace::{Result, Workspace},
};
pub use portable::roots;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Local,
    Claude {
        builtin: bool,
    },
    Codex,
    Portable {
        body: std::sync::Arc<str>,
        issue: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub kind: Kind,
    pub name: String,
    pub source: String,
    pub description: String,
    pub id: String,
}

impl Skill {
    pub fn issue(&self) -> Option<&str> {
        match &self.kind {
            Kind::Portable { issue, .. } => issue.as_deref(),
            _ => None,
        }
    }
    pub fn delegatable(&self) -> bool {
        matches!(
            self.kind,
            Kind::Claude { builtin: false } | Kind::Codex | Kind::Portable { issue: None, .. }
        )
    }
    pub fn available(&self, w: &Workspace) -> bool {
        self.issue().is_none() && !w.hidden_skills.contains(&self.id)
    }
    fn expand(&self, message: &str) -> Option<String> {
        let Kind::Portable { body, .. } = &self.kind else {
            return None;
        };
        let args = message
            .split_once(char::is_whitespace)
            .map_or("", |(_, args)| args.trim_start());
        let prompt = if body.contains("$ARGUMENTS") {
            body.replace("$ARGUMENTS", args)
        } else {
            format!("{body}\n\n{args}")
        };
        Some(format!(
            "Apply the following user-selected skill ({}). Existing instructions and permissions still apply.\n\n{prompt}",
            self.name
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub name: String,
    pub id: Option<String>,
    pub delegated: bool,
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
            delegated: false,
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

pub async fn catalog(
    agent: &Agent,
    folder: &Path,
    main: bool,
    config: &Path,
    w: &Workspace,
) -> Result<Vec<Skill>> {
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
    skills.extend(portable::collect(
        agent.kind,
        config,
        (!main).then_some(folder),
        w,
    ));
    skills.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    skills.dedup_by(|a, b| a.id == b.id && a.name == b.name);
    Ok(skills)
}

pub fn load(
    agent: Agent,
    folder: PathBuf,
    main: bool,
    config: PathBuf,
    all: bool,
) -> async_channel::Receiver<Result<Vec<Skill>>> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let result = runtime::run(async {
            let w = Workspace::load(&config)?;
            let mut skills = catalog(&agent, &folder, main, &config, &w).await?;
            if !all {
                skills.retain(|s| s.available(&w));
            }
            Ok(skills)
        });
        let _ = tx.send_blocking(result);
    });
    rx
}

impl runtime::Turn {
    pub async fn resolve_command(&mut self) -> Result<Option<Skill>> {
        let Some(request) = self.command.take() else {
            return Ok(None);
        };
        let mut items = catalog(
            &self.agent,
            &self.folder,
            self.main,
            &self.config,
            &self.workspace,
        )
        .await?;
        items.retain(|s| s.available(&self.workspace) && (!request.delegated || s.delegatable()));
        let skill = request.resolve(items)?;
        if let Some(expanded) = skill.expand(&self.message) {
            self.message = expanded;
            return Ok(None);
        }
        Ok(Some(skill))
    }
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
            kind: Kind::Codex,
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

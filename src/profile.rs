use crate::credentials;
use gtk::glib;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Codex,
    Claude,
    Custom,
    Native,
    #[serde(skip)]
    Shell,
}

impl Profile {
    pub fn supports_chat(self) -> bool {
        matches!(self, Self::Codex | Self::Claude | Self::Native)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Custom => "Custom",
            Self::Native => "Ryn Native",
            Self::Shell => "Terminal",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Custom | Self::Native => "",
            Self::Shell => "/bin/sh",
        }
    }

    pub fn directory_key(self) -> &'static str {
        match self {
            Self::Codex => "CODEX_HOME",
            Self::Claude => "CLAUDE_CONFIG_DIR",
            _ => "XDG_CONFIG_HOME",
        }
    }
}

type Environment = HashMap<OsString, OsString>;
pub struct Launch {
    pub argv: Vec<OsString>,
    pub environment: Environment,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub executable: String,
    pub arguments: String,
    pub env_file: Option<PathBuf>,
    pub mappings: BTreeMap<String, String>,
    pub variables: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, String>,
    pub check: String,
    pub login: String,
    pub required_file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default = "crate::workspace::uuid")]
    pub id: String,
    #[serde(default)]
    pub options: crate::workspace::Options,
    pub name: String,
    pub kind: Profile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<Config>,
}

impl From<Profile> for Agent {
    fn from(kind: Profile) -> Self {
        Self {
            id: crate::workspace::uuid(),
            options: crate::workspace::Options {
                stream: true,
                ..Default::default()
            },
            name: kind.name().into(),
            kind,
            directory: None,
            custom: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Connection {
    SignedIn,
    SignIn,
    Configured,
    Missing(String),
    Setup(String),
}

pub fn path_input(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match text.strip_prefix("~/") {
        Some(path) => glib::home_dir().join(path),
        None => PathBuf::from(text),
    })
}

fn migrate(record: &mut serde_json::Value) -> Result<bool, String> {
    let kind = match record["kind"].as_str() {
        Some("CodexCcr") => Profile::Codex,
        Some("ClaudeCcr") => Profile::Claude,
        _ => return Ok(false),
    };
    record["kind"] = serde_json::json!(kind);
    let mut agent: Agent =
        serde_json::from_value(record.take()).map_err(|_| "Invalid legacy profile.")?;
    let mut config = Config {
        env_file: Some(glib::home_dir().join(".config/ccr/env")),
        ..Default::default()
    };
    if kind == Profile::Codex {
        config.arguments = "-p ccr".into();
        config.required_file = "ccr.config.toml".into();
        config
            .mappings
            .insert("CCR_API_KEY".into(), "ANTHROPIC_API_KEY".into());
    } else {
        for key in ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL"] {
            config.mappings.insert(key.into(), key.into());
        }
    }
    agent.custom = Some(config);
    *record = serde_json::json!(agent);
    Ok(true)
}

fn valid_key(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
}

fn split(input: &str) -> Result<Vec<OsString>, String> {
    let parts = shell_words::split(input).map_err(|_| "Check quotes in arguments and commands.")?;
    Ok(parts.into_iter().map(OsString::from).collect())
}

fn resolve(program: &OsStr) -> Result<OsString, String> {
    let path = Path::new(program);
    glib::find_program_in_path(path)
        .or_else(|| glib::find_program_in_path(glib::home_dir().join(".local/bin").join(path)))
        .map(PathBuf::into_os_string)
        .ok_or_else(|| {
            format!(
                "Couldn’t find {}. Check the executable and PATH.",
                path.display()
            )
        })
}

impl Agent {
    pub fn load(config: &Path) -> Result<Vec<Self>, String> {
        let mut changed = false;
        let mut records: Vec<serde_json::Value> = match fs::read(config.join("profiles.json")) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| "Could not read profiles.json")?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = match fs::read_to_string(config.join("profile")) {
                    Ok(name) => name,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
                    Err(e) => return Err(e.to_string()),
                };
                let kind = match name.trim() {
                    "Codex CCR" => "CodexCcr",
                    "Claude CCR" => "ClaudeCcr",
                    "Codex" | "Claude" => name.trim(),
                    _ => return Ok(vec![]),
                };
                changed = true;
                vec![serde_json::json!({"name":name.trim(),"kind":kind})]
            }
            Err(e) => return Err(e.to_string()),
        };
        for record in &mut records {
            changed |= record.get("id").is_none();
            changed |= migrate(record)?;
        }
        let agents = serde_json::from_value::<Vec<Self>>(records.into())
            .map_err(|_| "Could not read profiles.json")?;
        Self::validate(&agents)?;
        if changed {
            Self::save(config, &agents)?;
        }
        Ok(agents)
    }

    pub fn validate(agents: &[Self]) -> Result<(), String> {
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        for agent in agents {
            if !glib::uuid_string_is_valid(&agent.id) || !ids.insert(&agent.id) {
                return Err("Invalid or duplicate profile ID.".into());
            }
            agent.options.validate()?;
            if agent.kind == Profile::Native
                && (agent.options.provider.is_empty()
                    || agent.options.model.is_empty()
                    || agent.custom.is_some())
            {
                return Err("Select a provider and model for Ryn Native.".into());
            }
            let name = agent.name.trim();
            if name.is_empty()
                || name.chars().count() > 40
                || name.chars().any(char::is_control)
                || agent.kind == Profile::Shell
            {
                return Err("Choose a profile name between 1 and 40 characters.".into());
            }
            if !names.insert(name.to_lowercase()) {
                return Err("A profile with this name already exists.".into());
            }
            if agent
                .directory
                .as_ref()
                .is_some_and(|dir| !dir.is_absolute())
            {
                return Err("Use an absolute path for the CLI config folder.".into());
            }
            if agent.kind == Profile::Custom
                && agent
                    .custom
                    .as_ref()
                    .is_none_or(|c| c.executable.trim().is_empty())
            {
                return Err("Enter an executable for this agent.".into());
            }
            if let Some(c) = &agent.custom {
                if [
                    &c.executable,
                    &c.arguments,
                    &c.check,
                    &c.login,
                    &c.required_file,
                ]
                .into_iter()
                .chain(c.variables.values())
                .any(|value| value.contains('\0'))
                    || c.secrets
                        .values()
                        .any(|id| id.contains('\0') || !glib::uuid_string_is_valid(id))
                {
                    return Err("Invalid profile value or secret reference.".into());
                }
                split(&c.arguments)?;
                for command in [&c.check, &c.login] {
                    if !command.is_empty() && split(command)?.first().is_none_or(|s| s.is_empty()) {
                        return Err("Enter a valid command.".into());
                    }
                }
                if c.env_file.as_ref().is_some_and(|p| !p.is_absolute())
                    || (!c.mappings.is_empty() && c.env_file.is_none())
                {
                    return Err("Choose an environment file for these mappings.".into());
                }
                if !c
                    .mappings
                    .values()
                    .chain(c.mappings.keys())
                    .chain(c.secrets.keys())
                    .chain(c.variables.keys())
                    .all(|s| valid_key(s))
                {
                    return Err("Use valid environment variable names.".into());
                }
                if c.secrets.keys().any(|k| c.variables.contains_key(k))
                    || c.mappings
                        .keys()
                        .any(|k| c.variables.contains_key(k) || c.secrets.contains_key(k))
                {
                    return Err("Duplicate environment variable.".into());
                }
            }
        }
        Ok(())
    }

    pub fn save(config: &Path, agents: &[Self]) -> Result<(), String> {
        Self::validate(agents)?;
        fs::create_dir_all(config).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(agents).map_err(|e| e.to_string())?;
        glib::file_set_contents(config.join("profiles.json"), &bytes).map_err(|e| e.to_string())
    }

    fn program(&self) -> OsString {
        if self.kind == Profile::Shell {
            return env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        }
        self.custom
            .as_ref()
            .and_then(|c| path_input(&c.executable))
            .map(PathBuf::into_os_string)
            .unwrap_or_else(|| self.kind.program().into())
    }

    pub fn prepare(&self, folder: &Path) -> Result<Launch, String> {
        if !folder.is_dir() {
            return Err("Choose an existing project folder.".into());
        }
        let program = resolve(&self.program())?;
        self.configure(
            program,
            folder,
            env::vars_os().collect(),
            credentials::lookup,
        )
    }

    fn configure(
        &self,
        program: OsString,
        folder: &Path,
        mut vars: Environment,
        lookup: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Launch, String> {
        for key in [
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "OPENAI_BASE_URL",
            "CLAUDE_MODE",
            "CODEX_MODE",
            "CODEX_THREAD_ID",
            "CODEX_SESSION_ID",
            "TERMINFO",
            "TERM_PROGRAM",
            "NO_COLOR",
        ] {
            vars.remove(OsStr::new(key));
        }
        vars.retain(|key, _| !key.as_encoded_bytes().ends_with(b"_API_KEY"));
        vars.insert("TERM".into(), "xterm-256color".into());
        vars.insert("COLORTERM".into(), "truecolor".into());
        vars.insert("PWD".into(), folder.into());
        let mut argv = vec![program];
        if let Some(c) = &self.custom {
            argv.extend(split(&c.arguments)?);
            if let Some(file) = &c.env_file {
                let contents = fs::read_to_string(file)
                    .map_err(|e| format!("Cannot read {} ({e})", file.display()))?;
                let source = assignments(&contents, &c.mappings)?;
                if c.mappings.is_empty() {
                    for (key, value) in source {
                        if let Some(value) = value {
                            vars.insert(key.into(), value.into());
                        } else {
                            vars.remove(OsStr::new(&key));
                        }
                    }
                } else {
                    for (target, key) in &c.mappings {
                        let value = source
                            .get(key)
                            .and_then(Option::as_ref)
                            .filter(|v| !v.is_empty())
                            .ok_or_else(|| {
                                format!("Missing or empty {key} in environment file.")
                            })?;
                        vars.insert(target.into(), value.into());
                    }
                }
            }
            for (key, value) in &c.variables {
                vars.insert(key.into(), value.into());
            }
            for (key, id) in &c.secrets {
                vars.insert(key.into(), lookup(id)?.into());
            }
        }
        let key = self.kind.directory_key();
        if let Some(dir) = &self.directory {
            if !dir.is_dir() {
                return Err(format!("Cannot find CLI config folder {}", dir.display()));
            }
            vars.insert(key.into(), dir.into());
        }
        if let Some(c) = &self.custom
            && !c.required_file.is_empty()
        {
            let base = vars
                .get(OsStr::new(key))
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    glib::home_dir().join(match self.kind {
                        Profile::Codex => ".codex",
                        Profile::Claude => ".claude",
                        _ => ".config",
                    })
                });
            let path = base.join(&c.required_file);
            if !path.is_file() {
                return Err(format!("Missing required file {}", c.required_file));
            }
        }
        Ok(Launch {
            argv,
            environment: vars,
        })
    }

    fn command(&self, login: bool) -> Result<Option<Vec<OsString>>, String> {
        if let Some(c) = &self.custom {
            let mut argv = split(if login { &c.login } else { &c.check })?;
            if argv.is_empty() {
                return Ok(None);
            }
            argv[0] = resolve(
                &path_input(&argv[0].to_string_lossy())
                    .ok_or("Invalid command.")?
                    .into_os_string(),
            )?;
            return Ok(Some(argv));
        }
        let args = match (self.kind, login) {
            (Profile::Codex, true) => "login",
            (Profile::Claude, true) => "auth login",
            (Profile::Codex, false) => "login status",
            (Profile::Claude, false) => "auth status --json",
            _ => return Ok(None),
        };
        let mut argv = vec![resolve(&self.program())?];
        argv.extend(split(args)?);
        Ok(Some(argv))
    }

    pub fn login(&self) -> Result<Launch, String> {
        let argv = self
            .command(true)?
            .ok_or("No login command. Edit the profile or sign in externally.")?;
        let mut launch = self.prepare(&glib::home_dir())?;
        launch.argv = argv;
        Ok(launch)
    }

    pub fn connection(&self) -> Connection {
        if self.kind == Profile::Native {
            return Connection::Configured;
        }
        if let Err(e) = resolve(&self.program()) {
            return Connection::Missing(e);
        }
        self.check().unwrap_or_else(Connection::Setup)
    }

    fn check(&self) -> Result<Connection, String> {
        let home = glib::home_dir();
        let mut launch = self.prepare(&home)?;
        let Some(argv) = self.command(false)? else {
            return Ok(Connection::Configured);
        };
        launch.argv = argv;
        check_login(
            self.kind == Profile::Claude && self.custom.is_none(),
            &home,
            launch,
        )
    }
}

fn check_login(claude_json: bool, home: &Path, launch: Launch) -> Result<Connection, String> {
    let output = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "8"])
        .args(launch.argv)
        .current_dir(home)
        .env_clear()
        .envs(launch.environment)
        .stdin(Stdio::null())
        .stdout(if claude_json {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "Unable to run the CLI status check.")?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err("The CLI status check failed or timed out. Refresh to try again.".into());
    }
    let signed_in = if claude_json {
        serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .ok()
            .and_then(|value| value.get("loggedIn")?.as_bool())
            .ok_or("Claude did not report a login status.")?
    } else {
        output.status.success()
    };
    Ok(if signed_in {
        Connection::SignedIn
    } else {
        Connection::SignIn
    })
}

fn assignments(
    contents: &str,
    mappings: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Option<String>>, String> {
    let mut values = BTreeMap::new();
    let selected = |key: &str| mappings.is_empty() || mappings.values().any(|source| source == key);
    for (i, line) in contents.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let invalid = || format!("Invalid environment assignment on line {}.", i + 1);
        if let Some(names) = line
            .strip_prefix("unset")
            .filter(|rest| rest.starts_with(char::is_whitespace))
        {
            let names = shell_words::split(names).map_err(|_| invalid())?;
            if names.is_empty() || names.iter().any(|name| !valid_key(name)) {
                return Err(invalid());
            }
            for name in names {
                if selected(&name) {
                    values.insert(name, None);
                }
            }
            continue;
        }
        let line = line
            .strip_prefix("export")
            .filter(|s| s.starts_with(char::is_whitespace))
            .unwrap_or(line)
            .trim_start();
        let key = line.split_once('=').map_or(line, |(key, _)| key);
        if !selected(key) {
            continue;
        }
        if !valid_key(key) || line.contains('\0') {
            return Err(invalid());
        }
        let parts = shell_words::split(line).map_err(|_| invalid())?;
        let [assignment] = parts.as_slice() else {
            return Err(invalid());
        };
        let (_, value) = assignment.split_once('=').ok_or_else(invalid)?;
        values.insert(key.into(), Some(value.to_owned()));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(executable: &str) -> Agent {
        Agent {
            custom: Some(Config {
                executable: executable.into(),
                ..Default::default()
            }),
            ..Profile::Custom.into()
        }
    }

    #[test]
    fn migrates_only_the_saved_default_and_keeps_an_empty_list_empty() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path();
        assert!(Agent::load(config).unwrap().is_empty());
        fs::write(config.join("profile"), "Claude CCR").unwrap();
        let mut agents = Agent::load(config).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].kind, Profile::Claude);
        assert_eq!(agents[0].name, "Claude CCR");
        assert_eq!(
            agents[0].custom.as_ref().unwrap().env_file,
            Some(glib::home_dir().join(".config/ccr/env"))
        );
        agents.insert(
            0,
            Agent {
                name: "Work".into(),
                directory: Some(config.into()),
                ..Profile::Codex.into()
            },
        );
        Agent::save(config, &agents).unwrap();
        assert_eq!(Agent::load(config).unwrap(), agents);
        agents[1].name = "work".into();
        assert!(Agent::save(config, &agents).is_err());
        Agent::save(config, &[]).unwrap();
        assert!(Agent::load(config).unwrap().is_empty());
    }

    #[test]
    fn migration_preserves_order_and_isolates_router_keys() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.join("profiles.json");
        fs::write(
            &path,
            serde_json::json!([
                {"kind":"CodexCcr","name":"Remote","directory":root},
                {"kind":"ClaudeCcr","name":"Work"},
                {"kind":"Codex","name":"Local"}
            ])
            .to_string(),
        )
        .unwrap();
        let mut agents = Agent::load(root).unwrap();
        assert!(!fs::read_to_string(path).unwrap().contains("Ccr"));
        assert_eq!(Agent::load(root).unwrap(), agents);
        assert_eq!(agents[0].name, "Remote");
        assert_eq!(agents[0].directory.as_deref(), Some(root));
        let file = root.join("env");
        fs::write(&file,"export ANTHROPIC_API_KEY='router=key'\nexport ANTHROPIC_BASE_URL=\"http://localhost\"\nunset ANTHROPIC_AUTH_TOKEN\nOTHER=test").unwrap();
        for agent in &mut agents[..2] {
            agent.custom.as_mut().unwrap().env_file = Some(file.clone());
        }
        let prepare = |agent: &Agent| {
            agent.configure(
                agent.kind.program().into(),
                root,
                Environment::from([
                    ("CCR_API_KEY".into(), "inherited".into()),
                    ("ANTHROPIC_AUTH_TOKEN".into(), "inherited".into()),
                    ("OPENAI_API_KEY".into(), "inherited".into()),
                ]),
                |_| unreachable!(),
            )
        };
        assert!(prepare(&agents[0]).is_err());
        fs::write(root.join("ccr.config.toml"), "").unwrap();
        for (i, agent) in agents.iter().enumerate() {
            let launch = prepare(agent).unwrap();
            let get = |key: &str| {
                launch
                    .environment
                    .get(OsStr::new(key))
                    .and_then(|v| v.to_str())
            };
            assert_eq!(get("CCR_API_KEY"), (i == 0).then_some("router=key"));
            assert_eq!(get("ANTHROPIC_API_KEY"), (i == 1).then_some("router=key"));
            assert_eq!(
                get("ANTHROPIC_BASE_URL"),
                (i == 1).then_some("http://localhost")
            );
            for name in ["OTHER", "OPENAI_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
                assert_eq!(get(name), None);
            }
            if i == 0 {
                assert_eq!(launch.argv, ["codex", "-p", "ccr"]);
            }
        }
        fs::write(&file, "ANTHROPIC_API_KEY=").unwrap();
        assert!(prepare(&agents[0]).is_err());
        assert!(prepare(&agents[1]).is_err());
    }

    #[test]
    fn invalid_profiles_do_not_overwrite_existing_data() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("profiles.json");
        let invalid = r#"[{"name":"Work","kind":"ClaudeCcr"},{"name":"Unknown","kind":"Future"}]"#;
        fs::write(&path, invalid).unwrap();
        assert!(Agent::load(temp.path()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), invalid);
        assert!(Agent::validate(&[custom("")]).is_err());
        let mut agent = custom("test");
        agent
            .custom
            .as_mut()
            .unwrap()
            .variables
            .insert("123".into(), "".into());
        assert!(Agent::validate(&[agent]).is_err());
        let mut agent = custom("test");
        agent.custom.as_mut().unwrap().arguments = "'bad".into();
        assert!(Agent::validate(&[agent]).is_err());
    }

    #[test]
    fn unmapped_env_file_applies_unsets_in_order_without_running_commands() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("env");
        fs::write(&file, "export ANTHROPIC_BASE_URL=https://example.invalid\nexport ANTHROPIC_API_KEY='test key'\nunset ANTHROPIC_AUTH_TOKEN\nFIRST=before\nunset FIRST SECOND # clean up\nSECOND=after\nunset INHERITED\n").unwrap();
        let agent = Agent {
            custom: Some(Config {
                env_file: Some(file),
                ..Default::default()
            }),
            ..Profile::Claude.into()
        };
        let launch = agent
            .configure(
                "claude".into(),
                temp.path(),
                Environment::from([
                    ("ANTHROPIC_AUTH_TOKEN".into(), "old".into()),
                    ("INHERITED".into(), "old".into()),
                ]),
                |_| unreachable!(),
            )
            .unwrap();
        let vars = launch.environment;
        assert_eq!(vars[OsStr::new("ANTHROPIC_API_KEY")], "test key");
        assert_eq!(
            vars[OsStr::new("ANTHROPIC_BASE_URL")],
            "https://example.invalid"
        );
        assert_eq!(vars[OsStr::new("SECOND")], "after");
        for key in ["FIRST", "INHERITED", "ANTHROPIC_AUTH_TOKEN"] {
            assert!(!vars.contains_key(OsStr::new(key)));
        }
        for line in [
            "unset",
            "unset BAD-KEY",
            "unset NAME; echo hello",
            "unset $(whoami)",
        ] {
            assert!(assignments(line, &BTreeMap::new()).is_err());
        }
    }

    #[test]
    fn configuration_and_credentials_are_scoped_to_the_launch() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let file = dir.join("env");
        fs::write(
            &file,
            "# comment\nFOO='from file'\nBAR=1\nHASH=#token\nLITERAL='$(touch unwanted)'",
        )
        .unwrap();
        for kind in [Profile::Codex, Profile::Claude, Profile::Custom] {
            let agent = Agent {
                kind,
                directory: Some(dir.into()),
                custom: Some(Config {
                    executable: "/bin/true".into(),
                    arguments: "--mode 'with spaces' '$HOME'".into(),
                    variables: BTreeMap::from([("BAR".into(), "2".into())]),
                    secrets: BTreeMap::from([("SECRET".into(), glib::uuid_string_random().into())]),
                    env_file: Some(file.clone()),
                    ..Default::default()
                }),
                ..kind.into()
            };
            Agent::save(dir, std::slice::from_ref(&agent)).unwrap();
            let launch = agent
                .configure("test".into(), dir, Environment::new(), |_| {
                    Ok("fake-credential".into())
                })
                .unwrap();
            assert_eq!(launch.argv, ["test", "--mode", "with spaces", "$HOME"]);
            assert_eq!(launch.environment[OsStr::new(kind.directory_key())], dir);
            for (key, value) in [
                ("FOO", "from file"),
                ("BAR", "2"),
                ("HASH", "#token"),
                ("LITERAL", "$(touch unwanted)"),
                ("SECRET", "fake-credential"),
            ] {
                assert_eq!(launch.environment[OsStr::new(key)], value);
            }
            assert!(
                !fs::read_to_string(dir.join("profiles.json"))
                    .unwrap()
                    .contains("fake-credential")
            );
            assert!(
                agent
                    .configure("test".into(), dir, Environment::new(), |_| Err(
                        "locked".into()
                    ))
                    .is_err()
            );
        }
        assert!(
            assignments("INVALID='sensitive", &BTreeMap::new())
                .unwrap_err()
                .find("sensitive")
                .is_none()
        );
    }

    #[test]
    fn custom_commands_are_explicit_and_distinct_from_chat_arguments() {
        let mut agent = custom("/bin/false");
        assert_eq!(agent.connection(), Connection::Configured);
        assert!(agent.login().is_err());
        let config = agent.custom.as_mut().unwrap();
        config.check = "/bin/true".into();
        config.arguments = "--chat".into();
        config.login = "/bin/echo 'sign in'".into();
        assert_eq!(agent.connection(), Connection::SignedIn);
        assert_eq!(agent.login().unwrap().argv[1..], ["sign in"]);
        agent.custom.as_mut().unwrap().check = "/bin/false".into();
        assert_eq!(agent.connection(), Connection::SignIn);
        assert!(matches!(
            custom("/nonexistent/ryn-test").connection(),
            Connection::Missing(_)
        ));
    }

    #[test]
    fn status_checks_distinguish_login_from_cli_failures() {
        let root = tempfile::tempdir().unwrap();
        let probe = |claude, script: &str| {
            check_login(
                claude,
                root.path(),
                Launch {
                    argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
                    environment: Environment::new(),
                },
            )
        };
        assert_eq!(probe(false, "exit 0").unwrap(), Connection::SignedIn);
        assert_eq!(probe(false, "exit 1").unwrap(), Connection::SignIn);
        assert!(probe(false, "exit 124").is_err());
        assert_eq!(
            probe(true, r#"echo '{"loggedIn":true}'"#).unwrap(),
            Connection::SignedIn
        );
        assert_eq!(
            probe(
                true,
                r#"echo '{"loggedIn":false}'
exit 1"#
            )
            .unwrap(),
            Connection::SignIn
        );
        assert!(probe(true, "echo invalid").is_err());
    }
}

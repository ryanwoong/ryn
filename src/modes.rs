//! Approval modes: how much a Claude Code or Codex chat may do without asking.
//!
//! An empty mode leaves the choice to the CLI's own settings.
use crate::{
    icons::Icon,
    profile::{Agent, Profile},
};

pub struct Mode {
    /// The value saved in profiles and chats.
    pub id: &'static str,
    /// The name in menus.
    pub title: &'static str,
    /// The name on the composer button.
    pub short: &'static str,
    pub detail: &'static str,
    pub icon: Icon,
    /// Runs tools without asking: shown in the danger color and confirmed first.
    pub danger: bool,
}

const CLAUDE: &[Mode] = &[
    Mode {
        id: "manual",
        title: "Ask first",
        short: "Ask first",
        detail: "Asks before edits, commands and other tools.",
        icon: Icon::Shield,
        danger: false,
    },
    Mode {
        id: "acceptEdits",
        title: "Accept edits",
        short: "Accept edits",
        detail: "Edits files without asking. Asks before commands.",
        icon: Icon::Edit,
        danger: false,
    },
    Mode {
        id: "plan",
        title: "Plan",
        short: "Plan",
        detail: "Reads and plans without changing files, then asks to start.",
        icon: Icon::Plan,
        danger: false,
    },
    Mode {
        id: "auto",
        title: "Auto",
        short: "Auto",
        detail: "Claude approves safe actions and asks about risky ones.",
        icon: Icon::Sparkle,
        danger: false,
    },
    Mode {
        id: "dontAsk",
        title: "Don’t ask",
        short: "Don’t ask",
        detail: "Denies any tool your Claude settings don’t already allow.",
        icon: Icon::Lock,
        danger: false,
    },
    Mode {
        id: "bypassPermissions",
        title: "Bypass permissions",
        short: "Bypass",
        detail: "Runs every tool, edit and command without asking.",
        icon: Icon::Bolt,
        danger: true,
    },
];

const CODEX: &[Mode] = &[
    Mode {
        id: "read-only",
        title: "Read only",
        short: "Read only",
        detail: "Reads files. Asks before edits, commands or network access.",
        icon: Icon::Eye,
        danger: false,
    },
    Mode {
        id: "auto",
        title: "Auto",
        short: "Auto",
        detail: "Edits and runs commands in the project. Asks before going outside it.",
        icon: Icon::Sparkle,
        danger: false,
    },
    Mode {
        id: "full-access",
        title: "Full access",
        short: "Full access",
        detail: "Edits, runs commands and uses the network anywhere without asking.",
        icon: Icon::Bolt,
        danger: true,
    },
];

/// The modes a kind of agent offers, or none.
pub fn list(kind: Profile) -> &'static [Mode] {
    match kind {
        Profile::Claude => CLAUDE,
        Profile::Codex => CODEX,
        _ => &[],
    }
}

pub fn find(kind: Profile, id: &str) -> Option<&'static Mode> {
    list(kind).iter().find(|m| m.id == id)
}

pub fn dangerous(kind: Profile, id: &str) -> bool {
    find(kind, id).is_some_and(|m| m.danger)
}

/// The Codex approval policy and sandbox for a mode. The default keeps
/// Ryn's approvals and the sandbox from the Codex config.
pub fn codex(id: &str) -> (&'static str, Option<&'static str>) {
    match id {
        "read-only" => ("on-request", Some("read-only")),
        "auto" => ("on-request", Some("workspace-write")),
        "full-access" => ("never", Some("danger-full-access")),
        _ => ("on-request", None),
    }
}

/// Delegated chats run without you watching, so they never skip approvals.
pub fn restrict(mut agent: Agent, delegated: bool) -> Agent {
    if delegated && dangerous(agent.kind, &agent.options.mode) {
        agent.options.mode.clear();
    }
    agent
}

/// The mode to return to once Claude's plan is approved: the profile's
/// own mode, or asking first.
pub fn after_plan(profile: &str) -> &str {
    if profile.is_empty() || profile == "plan" {
        "manual"
    } else {
        profile
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bypass_and_full_access_are_dangerous() {
        let danger: Vec<_> = [Profile::Claude, Profile::Codex]
            .into_iter()
            .flat_map(list)
            .filter(|m| m.danger)
            .map(|m| m.id)
            .collect();
        assert_eq!(danger, ["bypassPermissions", "full-access"]);
        assert!(list(Profile::Native).is_empty());
        assert!(find(Profile::Codex, "bypassPermissions").is_none());
    }

    #[test]
    fn delegated_chats_drop_dangerous_modes() {
        let mut agent = Agent::from(Profile::Codex);
        agent.options.mode = "full-access".into();
        assert_eq!(restrict(agent.clone(), false).options.mode, "full-access");
        assert_eq!(restrict(agent.clone(), true).options.mode, "");
        agent.options.mode = "auto".into();
        assert_eq!(restrict(agent, true).options.mode, "auto");
    }

    #[test]
    fn codex_modes_set_policy_and_sandbox() {
        assert_eq!(codex(""), ("on-request", None));
        assert_eq!(codex("unknown"), ("on-request", None));
        assert_eq!(codex("auto"), ("on-request", Some("workspace-write")));
        assert_eq!(codex("full-access"), ("never", Some("danger-full-access")));
    }

    #[test]
    fn approving_a_plan_returns_to_the_profile_mode() {
        assert_eq!(after_plan(""), "manual");
        assert_eq!(after_plan("plan"), "manual");
        assert_eq!(after_plan("acceptEdits"), "acceptEdits");
    }
}

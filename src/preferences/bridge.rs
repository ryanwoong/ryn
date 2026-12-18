use super::*;
use crate::runtime::mcp::{self, Activity};
use std::cell::RefCell;

#[derive(Default)]
struct Listener {
    clients: usize,
    initialized: bool,
    failed: bool,
}

pub struct BridgePanel {
    card: Box,
    hint: gtk::Label,
    status: gtk::Label,
    detail: gtk::Label,
    turns: RefCell<BTreeMap<String, Listener>>,
}

impl BridgePanel {
    pub fn new() -> Self {
        let card = styled(Box::new(Vertical, 10), "bridge-card");
        let heading = Box::new(Horizontal, 9);
        heading.add(&icon(Icon::Mark, 19));
        heading.add(&label("Ryn bridge", "record-name"));
        heading.add(&label("Built in", "default-badge"));
        let status = label("Idle", "bridge-status");
        heading.pack_end(&status, false, false, 0);
        card.add(&heading);
        let detail = label(
            "Starts automatically for managed Claude Code and Codex chats.",
            "section",
        );
        detail.set_line_wrap(true);
        detail.set_max_width_chars(60);
        card.add(&detail);
        let hint = label("", "muted");
        hint.set_line_wrap(true);
        hint.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        hint.set_max_width_chars(64);
        hint.set_selectable(true);
        card.add(&hint);
        card.add(&gtk::Separator::new(Horizontal));
        let actions = Box::new(Horizontal, 12);
        let test = action(&actions, "Test bridge");
        let result = label("Runs locally without contacting a model.", "muted");
        result.set_max_width_chars(40);
        result.set_line_wrap(true);
        result.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        actions.pack_start(&result, true, true, 0);
        card.add(&actions);
        test.connect_clicked(move |test| {
            test.set_sensitive(false);
            result.set_text("Testing local connection…");
            result.style_context().remove_class("error");
            result.style_context().remove_class("passed");
            glib::MainContext::default().spawn_local(clone!(@weak test, @weak result => async move {
                match gtk::gio::spawn_blocking(mcp::test_bridge).await.unwrap_or_else(|_| Err("Could not run the test.".into())) {
                    Ok(()) => {
                        result.set_text("Passed · Local connection and tool list verified.");
                        result.style_context().add_class("passed");
                    }
                    Err(reason) => {
                        result.set_text(&format!("Test failed · {reason}"));
                        result.style_context().add_class("error");
                    }
                }
                test.set_sensitive(true);
            }));
        });
        Self {
            card,
            hint,
            status,
            detail,
            turns: RefCell::default(),
        }
    }

    pub(super) fn detach(&self) {
        if let Some(parent) = self.card.parent().and_downcast::<Box>() {
            parent.remove(&self.card);
        }
    }

    pub(super) fn add_to(&self, form: &Box, w: &Workspace, agents: &[Agent]) {
        let hint = match w.resolve(agents, None, "", "") {
            Ok(agent) if agent.kind == Profile::Native => format!(
                "Orchestrator uses {}. Ryn Native calls tools directly, so the bridge stays idle for this profile.",
                agent.name
            ),
            Ok(agent) if matches!(agent.kind, Profile::Claude | Profile::Codex) => {
                if crate::tools::policy(w, &agent, true, "projects") == Policy::Deny {
                    format!(
                        "Orchestrator uses {}. Project listing is disabled in Tool permissions.",
                        agent.name
                    )
                } else {
                    format!(
                        "Orchestrator uses {}. Try asking “List my Ryn projects and their default profiles.”",
                        agent.name
                    )
                }
            }
            _ => "Open Orchestrator to choose or create a profile. No extra server is required."
                .into(),
        };
        self.hint.set_text(&hint);
        form.add(&self.card);
    }

    pub fn update(&self, id: &str, activity: Activity) {
        let mut turns = self.turns.borrow_mut();
        let turn = turns.entry(id.to_owned()).or_default();
        match activity {
            Activity::Listening => (),
            Activity::Connected => {
                turn.initialized = true;
                turn.clients += 1;
            }
            Activity::Disconnected => turn.clients = turn.clients.saturating_sub(1),
            Activity::Failed => turn.failed = true,
        }
        self.refresh(&turns);
    }

    pub fn finish(&self, id: &str) {
        let mut turns = self.turns.borrow_mut();
        let Some(turn) = turns.remove(id) else { return };
        if turns.is_empty() {
            self.status.set_text("Idle");
            self.status.style_context().remove_class("connected");
            self.status.style_context().remove_class("error");
            self.detail.set_text(if turn.failed {
                "The last bridge failed. Check the chat for details."
            } else if turn.initialized {
                "The last agent connected successfully. Its turn ended."
            } else {
                "The last turn ended before an agent connected."
            });
        } else {
            self.refresh(&turns);
        }
    }

    fn refresh(&self, turns: &BTreeMap<String, Listener>) {
        let clients: usize = turns.values().map(|turn| turn.clients).sum();
        let failed = turns.values().any(|turn| turn.failed);
        let style = self.status.style_context();
        style.remove_class("connected");
        style.remove_class("error");
        if failed {
            self.status.set_text("Bridge error");
            style.add_class("error");
            self.detail
                .set_text("A bridge listener failed. Check the active chats for details.");
        } else if clients > 0 {
            self.status.set_text("Connected");
            style.add_class("connected");
            self.detail.set_text(&format!(
                "Active bridges · {}     Connected clients · {clients}",
                turns.len()
            ));
        } else {
            self.status.set_text("Listening");
            self.detail
                .set_text("Waiting for an agent to connect to the local bridge.");
        }
    }
}

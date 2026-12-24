//! The collapsible "Thought for 12s" section above a reply, as Claude,
//! ChatGPT and DeepSeek show it: the model's reasoning and the tool steps it
//! took, open while it thinks and folded away once the answer starts.
use super::{markdown, thinking::Thinking};
use crate::{
    icons::{Icon, icon},
    view::{button, label, styled},
};
use gtk::{
    Orientation::{Horizontal, Vertical},
    glib,
    prelude::*,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "lowercase")]
pub enum Step {
    Thinking(String),
    Tool(String),
}

/// What is saved with a reply: its steps and how long it thought.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Record {
    /// Adds reasoning text; true when it starts a new step.
    pub fn think(&mut self, delta: &str) -> bool {
        if let Some(Step::Thinking(text)) = self.steps.last_mut() {
            text.push_str(delta);
            return false;
        }
        if delta.trim().is_empty() {
            return false;
        }
        self.steps
            .push(Step::Thinking(delta.trim_start().to_owned()));
        true
    }

    pub fn tool(&mut self, text: &str) {
        self.steps.push(Step::Tool(text.trim().to_owned()));
    }

    /// The header once thinking is done, such as "Thought for 12s · 3 steps".
    pub fn summary(&self) -> String {
        let thought = self.steps.iter().any(|s| matches!(s, Step::Thinking(_)));
        let tools = self
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Tool(_)))
            .count();
        let verb = if thought { "Thought" } else { "Worked" };
        let mut text = match self.seconds {
            Some(0) | None => format!("{verb} briefly"),
            Some(s) if s < 60 => format!("{verb} for {s}s"),
            Some(s) => format!("{verb} for {}m {}s", s / 60, s % 60),
        };
        match tools {
            0 => {}
            1 => text.push_str(" · 1 step"),
            n => text.push_str(&format!(" · {n} steps")),
        }
        text
    }
}

pub struct Chain {
    pub root: gtk::Box,
    mark: Thinking,
    open: gtk::DrawingArea,
    closed: gtk::DrawingArea,
    revealer: gtk::Revealer,
    steps: gtk::Box,
    record: RefCell<Record>,
    current: RefCell<Option<gtk::Box>>,
    queued: Cell<bool>,
    started: Instant,
    settled: Cell<bool>,
}

impl Chain {
    fn build(record: Record, live: bool) -> Rc<Self> {
        let root = styled(gtk::Box::new(Vertical, 6), "chain");
        let head = gtk::Box::new(Horizontal, 6);
        let mark = Thinking::new(18);
        head.add(&mark.row);
        let open = icon(Icon::Chevron, 12);
        let closed = icon(Icon::ChevronRight, 12);
        for chevron in [&open, &closed] {
            chevron.set_no_show_all(true);
            head.add(chevron);
        }
        let header = button("chain-header", &head);
        header.set_halign(gtk::Align::Start);
        header.set_focus_on_click(false);
        root.add(&header);
        let steps = styled(gtk::Box::new(Vertical, 10), "chain-steps");
        let revealer = crate::transitions::row(&steps);
        root.add(&revealer);
        let chain = Rc::new(Self {
            root,
            mark,
            open,
            closed,
            revealer,
            steps,
            record: RefCell::new(Record::default()),
            current: RefCell::new(None),
            queued: Cell::new(false),
            started: Instant::now(),
            settled: Cell::new(!live),
        });
        for step in record.steps {
            match step {
                Step::Thinking(text) => {
                    chain.record.borrow_mut().think(&text);
                    let thought = chain.thought();
                    markdown::render(&thought, &text);
                }
                Step::Tool(text) => chain.tool(&text),
            }
        }
        chain.record.borrow_mut().seconds = record.seconds;
        // Saved chains are drawn and dropped, so toggling holds only the widgets.
        let (revealer, open, closed) = (&chain.revealer, &chain.open, &chain.closed);
        header.connect_clicked(
            glib::clone!(@weak revealer, @weak open, @weak closed => move |_| {
                let show = !revealer.reveals_child();
                revealer.set_reveal_child(show);
                open.set_visible(show);
                closed.set_visible(!show);
            }),
        );
        chain
    }

    /// A chain that fills in while the assistant works.
    pub fn live() -> Rc<Self> {
        let chain = Self::build(Record::default(), true);
        chain.mark.set_text("Thinking");
        chain.root.show_all();
        chain.reveal(true);
        chain
    }

    /// A saved chain, folded; `None` when there is nothing to show.
    pub fn saved(json: &str) -> Option<Rc<Self>> {
        let record = serde_json::from_str::<Record>(json).ok()?;
        if record.steps.is_empty() {
            return None;
        }
        let chain = Self::build(record, false);
        chain.mark.stop(&chain.record.borrow().summary());
        chain.root.show_all();
        chain.reveal(false);
        Some(chain)
    }

    fn reveal(&self, open: bool) {
        self.revealer.set_reveal_child(open);
        self.open.set_visible(open);
        self.closed.set_visible(!open);
    }

    /// Adds a box for a new stretch of reasoning and returns it.
    fn thought(&self) -> gtk::Box {
        let thought = styled(gtk::Box::new(Vertical, 6), "chain-thought");
        self.steps.add(&thought);
        thought.show();
        self.current.replace(Some(thought.clone()));
        thought
    }

    /// Streams reasoning text in, re-rendering at most every 60 ms.
    pub fn think(self: &Rc<Self>, delta: &str) {
        if self.record.borrow_mut().think(delta) {
            self.thought();
        }
        if !self.settled.get() {
            self.mark.set_text("Thinking");
        }
        if self.queued.replace(true) {
            return;
        }
        let chain = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            if let Some(chain) = chain.upgrade() {
                chain.flush();
            }
        });
    }

    fn flush(&self) {
        self.queued.set(false);
        let record = self.record.borrow();
        if let (Some(Step::Thinking(text)), Some(thought)) =
            (record.steps.last(), self.current.borrow().as_ref())
        {
            markdown::render(thought, text);
        }
    }

    /// Records a tool step, such as "Using ryn_files · README.md".
    pub fn tool(&self, text: &str) {
        self.record.borrow_mut().tool(text);
        self.current.replace(None);
        let row = styled(gtk::Box::new(Horizontal, 8), "chain-tool");
        row.add(&label("●", "chain-dot"));
        let name = label(text.trim(), "chain-tool-text");
        name.set_line_wrap(true);
        name.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        row.add(&name);
        self.steps.add(&row);
        row.show_all();
        if self.settled.get() {
            self.mark.stop(&self.record.borrow().summary());
            self.root.show();
        } else {
            self.mark.set_text(text);
        }
    }

    /// Ends the thinking phase once the answer starts: records how long it
    /// took and folds the chain, or hides it when there were no steps.
    pub fn settle(&self) {
        if self.settled.replace(true) {
            return;
        }
        self.flush();
        let mut record = self.record.borrow_mut();
        record.seconds = Some(self.started.elapsed().as_secs());
        if record.steps.is_empty() {
            self.root.hide();
            return;
        }
        self.mark.stop(&record.summary());
        drop(record);
        self.reveal(false);
    }

    /// The chain to save with the reply, if it has any steps.
    pub fn json(&self) -> Option<String> {
        let record = self.record.borrow();
        (!record.steps.is_empty())
            .then(|| serde_json::to_string(&*record).ok())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_merge_reasoning_and_summarize() {
        let mut record = Record::default();
        assert!(!record.think("  "));
        assert!(record.think("\nLooking at"));
        assert!(!record.think(" the README."));
        record.tool("Using ryn_files · README.md");
        assert!(record.think("Now the backend."));
        assert_eq!(
            record.steps,
            [
                Step::Thinking("Looking at the README.".into()),
                Step::Tool("Using ryn_files · README.md".into()),
                Step::Thinking("Now the backend.".into()),
            ]
        );
        record.seconds = Some(12);
        assert_eq!(record.summary(), "Thought for 12s · 1 step");
        record.seconds = Some(75);
        assert_eq!(record.summary(), "Thought for 1m 15s · 1 step");
        let tools = Record {
            seconds: Some(0),
            steps: vec![Step::Tool("a".into()), Step::Tool("b".into())],
        };
        assert_eq!(tools.summary(), "Worked briefly · 2 steps");
        let json = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap(), record);
        assert!(json.contains(r#"{"kind":"tool","text":"Using ryn_files · README.md"}"#));
    }
}

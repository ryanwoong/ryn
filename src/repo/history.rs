//! The History tab: commits on every branch with their graph, each commit
//! drawn as its author's picture, branch and tag labels, and which worktree or
//! pull request each branch belongs to. Click a commit to see its changes.
use super::{
    Page, ago,
    avatars::{self, Person},
    badge, clear, notice, pull_for,
};
use crate::view::Describe;
use crate::{
    App,
    git::{RefKind, graph},
    view::{button, clipped, label, styled},
};
use gtk::{
    Box,
    Orientation::{Horizontal, Vertical},
    glib::{self, clone},
    prelude::*,
};
use std::rc::Rc;

const LANE: f64 = 24.;
const EDGE: f64 = 16.;
/// A commit's picture on the graph.
const RADIUS: f64 = 10.;
/// Lanes drawn at most. Busier graphs are cut off at the right.
const MAX_LANES: usize = 10;
/// Lane colours, from the theme.
const COLORS: [&str; 5] = [
    "ryn_link",
    "ryn_live",
    "ryn_claude",
    "ryn_warning",
    "ryn_danger",
];

fn x(lane: usize) -> f64 {
    EDGE + lane as f64 * LANE
}

fn color(area: &gtk::DrawingArea, cr: &gtk::cairo::Context, lane: usize) {
    let name = COLORS[lane % COLORS.len()];
    if let Some(c) = area.style_context().lookup_color(name) {
        cr.set_source_rgba(c.red(), c.green(), c.blue(), 0.9);
    }
}

/// Draws one row of the graph from the top of the row to its bottom.
fn draw(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    row: &graph::Row,
    merge: bool,
    person: &Person,
) {
    let h = f64::from(area.allocated_height());
    let mid = h / 2.;
    cr.set_line_width(2.);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let visible = |lane: usize| lane < MAX_LANES;
    for &lane in row.through.iter().filter(|l| visible(**l)) {
        color(area, cr, lane);
        cr.move_to(x(lane), 0.);
        cr.line_to(x(lane), h);
        let _ = cr.stroke();
    }
    let node = row.lane.min(MAX_LANES - 1);
    for &lane in &row.into {
        let from = lane.min(MAX_LANES - 1);
        color(area, cr, lane);
        cr.move_to(x(from), 0.);
        cr.curve_to(x(from), mid * 0.6, x(node), mid * 0.4, x(node), mid);
        let _ = cr.stroke();
    }
    for &lane in &row.out {
        let to = lane.min(MAX_LANES - 1);
        color(area, cr, lane);
        cr.move_to(x(node), mid);
        cr.curve_to(x(node), mid + mid * 0.6, x(to), h - mid * 0.4, x(to), h);
        let _ = cr.stroke();
    }
    color(area, cr, row.lane);
    if merge {
        // A merge is a small ring: its picture is the branches it joins.
        cr.arc(x(node), mid, 4., 0., std::f64::consts::TAU);
        let _ = cr.stroke();
    } else {
        // The author's picture in a ring of its lane's colour.
        cr.arc(x(node), mid, RADIUS + 2., 0., std::f64::consts::TAU);
        let _ = cr.fill();
        avatars::draw(area, cr, x(node), mid, RADIUS, person);
    }
}

impl App {
    pub(super) fn render_history(self: &Rc<Self>, page: &Rc<Page>) {
        let list = &page.history;
        clear(list);
        let state = page.state.borrow();
        let commits = match &state.commits {
            None => return,
            Some(Err(e)) => return notice(list, &format!("Could not read history ({e})")),
            Some(Ok(commits)) if commits.is_empty() => {
                return notice(list, "No commits yet.");
            }
            Some(Ok(commits)) => commits,
        };
        let rows = graph::layout(
            commits
                .iter()
                .map(|c| (c.id.as_str(), c.parents.as_slice())),
        );
        let lanes = rows
            .iter()
            .map(graph::Row::width)
            .max()
            .unwrap_or(1)
            .min(MAX_LANES);
        let width = (x(lanes - 1) + EDGE) as i32;
        let pulls = state.all_pulls();
        let url = state.github.as_ref().map(|g| g.url.clone());
        let app = self;
        for (commit, row) in commits.iter().zip(rows) {
            let line = Box::new(Horizontal, 10);
            let area = gtk::DrawingArea::new();
            area.set_size_request(width, -1);
            let merge = commit.parents.len() > 1;
            let person = Person::author(&commit.author, &commit.email, &state.authors);
            area.connect_draw(move |area, cr| {
                draw(area, cr, &row, merge, &person);
                glib::Propagation::Stop
            });
            line.add(&area);
            let words = Box::new(Vertical, 3);
            words.set_valign(gtk::Align::Center);
            let text = Box::new(Horizontal, 6);
            let subject = clipped(&commit.subject, "commit-subject");
            subject.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.pack_start(&subject, true, true, 0);
            for r in &commit.refs {
                let tone = match r.kind {
                    RefKind::Head => "ref-head",
                    RefKind::Local => "ref-local",
                    RefKind::Remote => "ref-remote",
                    RefKind::Tag => "ref-tag",
                };
                let mut name = r.name.clone();
                if matches!(r.kind, RefKind::Head | RefKind::Local)
                    && let Some(p) = pull_for(pulls, &r.name)
                {
                    name.push_str(&format!(" · #{}", p.number));
                }
                let tag = badge(&name, tone);
                if matches!(r.kind, RefKind::Head | RefKind::Local)
                    && let Some(tree) = state
                        .trees
                        .iter()
                        .find(|t| t.worktree.branch.as_deref() == Some(r.name.as_str()))
                {
                    tag.describe(Some(&format!(
                        "Checked out in {}",
                        crate::display_path(tree.path())
                    )));
                    tag.style_context().add_class("ref-worktree");
                }
                text.add(&tag);
            }
            words.add(&text);
            let who = label(
                &format!("{} · {}", commit.author, ago(commit.time)),
                "repo-meta",
            );
            who.set_xalign(0.);
            words.add(&who);
            line.pack_start(&words, true, true, 0);
            let id = label(&commit.id[..commit.id.len().min(7)], "commit-id");
            id.set_valign(gtk::Align::Center);
            line.add(&id);
            let open = styled(button("commit-row", &line), "flat");
            open.describe(Some("Show this commit’s changes"));
            let project = page.project.clone();
            let id = commit.id.clone();
            let authors = state.authors.clone();
            let url = url.clone();
            open.connect_clicked(clone!(@weak app => move |_| {
                app.show_commit(&project, &id, authors.clone(), url.clone());
            }));
            list.add(&open);
        }
        if commits.len() >= 300 {
            let more = label("Showing the newest 300 commits.", "placeholder");
            more.set_margin_top(10);
            list.add(&more);
        }
        list.show_all();
    }
}

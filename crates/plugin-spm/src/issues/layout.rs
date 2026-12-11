//! Geometry of the issue panel. Narrow: the 我的问题 inbox, or one issue. Wide: the 问题
//! workspace with list, detail and people. The gate header stays put; the panes scroll.
use super::{
    Mark, PROPOSAL_ACTIONS, ProposalAction,
    panel::{State, Target, View, WORKSPACE_WIDTH},
    text::Lang,
};
use crate::board::{
    palette::Palette,
    text::{Fitter, Measure},
};
use crate::scene_builder::{Builder, r};
use pecofence_plugin_api::{
    scene::{NodeStyle, SceneNode},
    *,
};
use spm_contracts::*;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};

mod detail;
mod header;
mod list;
mod people;
mod search;

use detail::detail;
use header::header;
use list::{inbox, issue_list};
use people::{people, what_if};
use search::{search, suggestions};

pub struct Layout {
    pub nodes: Vec<SceneNode>,
    pub actions: Vec<(String, Target, RectDip)>,
    pub content_height: f32,
    pub field: RectDip,
}

type B<'a> = Builder<'a, Target>;

const LIST_W: f32 = 330.0;
const SIDE_W: f32 = 290.0;

fn kind_tone(kind: IssueKind, p: &Palette) -> [f32; 4] {
    match kind {
        IssueKind::Ar => p.accent_ink,
        IssueKind::Dts => p.danger,
        IssueKind::Risk => p.warning,
        _ => p.secondary,
    }
}

/// The word that says why an item is in the list. Always a word, with its tone.
fn flag(item: &IssueItem, lang: Lang, p: &Palette) -> (String, [f32; 4]) {
    if let Some(s) = item.severity {
        let tone = match s {
            DefectSeverity::Fatal | DefectSeverity::Major => p.danger,
            DefectSeverity::Normal => p.warning,
            DefectSeverity::Hint => p.secondary,
        };
        return (lang.severity(s).into(), tone);
    }
    if item.conflict.is_some() {
        return (format!("⇄ {}", lang.t("Source conflict flag")), p.warning);
    }
    if item.overdue {
        return (format!("! {}", lang.t("Overdue")), p.danger);
    }
    if item
        .queues
        .contains(&IssueQueue::AwaitingAssignmentConfirmation)
    {
        return (format!("? {}", lang.t("Owner unconfirmed")), p.warning);
    }
    if let Some(gate) = item.blocks_gate {
        return (
            format!("⊘ {} {}", lang.t("Blocks gate"), super::gate_name(gate)),
            p.danger,
        );
    }
    (item.status.clone(), p.secondary)
}

fn meta(item: &IssueItem, lang: Lang) -> String {
    let mut parts = vec![];
    match &item.conflict {
        Some(c) => parts.push(format!(
            "{} {} · {} {}",
            source_name(c.first.source),
            c.first.value,
            source_name(c.second.source),
            c.second.value
        )),
        None => {
            if let Some(owner) = &item.owner {
                parts.push(owner.clone());
            }
            parts.push(item.status.clone());
        }
    }
    if let Some(due) = item.due_at {
        parts.push(format!("{} {}", lang.t("Due"), due.format("%m-%d")));
    }
    parts.join(" · ")
}

fn source_name(source: SourceSystem) -> &'static str {
    match source {
        SourceSystem::Lark => "Lark",
        SourceSystem::Meegle => "Meegle",
        SourceSystem::Gerrit => "Gerrit",
        SourceSystem::Jenkins => "Jenkins",
        _ => "SPM",
    }
}

/// Greedy line breaking with the measured face; the last kept line ends in an ellipsis.
fn wrap(fitter: &Fitter<'_>, text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let mut lines = vec![];
    let mut line = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            lines.push(std::mem::take(&mut line));
            continue;
        }
        line.push(ch);
        if fitter.width(&line, size, 400) > width {
            line.pop();
            lines.push(std::mem::replace(&mut line, ch.to_string()));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.pop();
            last.push('…');
        }
    }
    lines
}

fn text_lines(b: &mut B<'_>, key: &str, x: f32, y: f32, w: f32, text: &str, lines: usize) -> f32 {
    let p = *b.p;
    let wrapped = wrap(
        &b.fitter.with_font(FontRole::PaperBody),
        text,
        13.0,
        w - 12.0,
        lines,
    );
    for (i, line) in wrapped.iter().enumerate() {
        b.label(
            &format!("{key}:{i}"),
            r(x, y + i as f32 * 19.0, w, 19.0),
            line.clone(),
            p.primary,
            13.0,
            FontRole::PaperBody,
        );
    }
    wrapped.len() as f32 * 19.0
}

fn heading(b: &mut B<'_>, key: &str, x: f32, y: f32, w: f32, title: &str, meta: &str) {
    let p = *b.p;
    b.node(
        key,
        r(x, y, w, 22.0),
        "heading",
        format!("{title} {meta}"),
        if meta.is_empty() {
            title.into()
        } else {
            format!("{title}   {meta}")
        },
        FontRole::Display,
        13.0,
        700,
        p.secondary,
        None,
        None,
    );
}

/// A pill-shaped control. Selected pills sit on the ground colour with accent ink.
fn pill(b: &mut B<'_>, key: &str, x: f32, y: f32, text: &str, on: bool, target: Target) -> f32 {
    let p = *b.p;
    let w = b.fitter.width(text, 12.0, 700) + 26.0;
    b.node(
        key,
        r(x, y, w, 26.0),
        "button",
        if on {
            format!("{text}, selected")
        } else {
            text.into()
        },
        text.into(),
        FontRole::Text,
        12.0,
        if on { 700 } else { 400 },
        if on { p.chip_on_text } else { p.primary },
        Some(if on { p.chip_on } else { p.card }),
        Some(target),
    );
    w
}

pub fn build(
    state: &State,
    focus: Option<&str>,
    scroll: f32,
    lang: Lang,
    viewport: RectDip,
    p: &Palette,
    measure: &dyn Measure,
    ids: &mut HashMap<String, u64>,
    next: &mut u64,
) -> Layout {
    let cache = RefCell::new(HashMap::new());
    let fitter = Fitter::new(measure, 1.0, &cache);
    let mut b = Builder {
        rows: vec![],
        scroll,
        nodes: vec![SceneNode {
            id: 1,
            parent: None,
            rect: viewport,
            role: "pane".into(),
            name: lang.t("Issues").into(),
            text: String::new(),
            action: None,
            style: NodeStyle {
                font: FontRole::Text,
                size: 13.0,
                weight: 400,
                foreground: p.primary,
                fill: Some(p.base),
                stroke: None,
                radius: 0.0,
                text_inset: [0.0, 0.0],
                align: TextAlign::TopLeading,
                path: None,
            },
        }],
        actions: vec![],
        ids,
        next,
        p,
        fitter,
        focus,
        top: 0.0,
        bottom: viewport.h,
    };
    let w = viewport.w;
    let wide = w >= WORKSPACE_WIDTH;
    let field = header(&mut b, state, lang, w, wide);
    let top = if wide { 112.0 } else { 108.0 };
    b.top = top;
    let y = top - scroll;
    let bottom = match (state.view, wide) {
        (View::Search, true) => {
            let main = search(&mut b, state, lang, 14.0, y, w - SIDE_W - 28.0);
            let side = suggestions(&mut b, state, lang, w - SIDE_W, y, SIDE_W - 14.0);
            main.max(side)
        }
        (View::Search, false) => {
            let main = search(&mut b, state, lang, 14.0, y, w - 28.0);
            suggestions(&mut b, state, lang, 14.0, main + 12.0, w - 28.0)
        }
        (View::Issues, true) => {
            let list = issue_list(&mut b, state, lang, 0.0, y, LIST_W);
            let main = detail(
                &mut b,
                state,
                lang,
                LIST_W + 8.0,
                y,
                w - LIST_W - SIDE_W - 16.0,
            );
            let side = people(&mut b, state, lang, w - SIDE_W, y, SIDE_W - 14.0);
            list.max(main).max(side)
        }
        (View::Issues, false) if state.narrow_detail && state.detail.is_some() => {
            let p = *b.p;
            b.node(
                "back",
                r(14.0, y, 140.0, 28.0),
                "button",
                lang.t("Back to my issues").into(),
                format!("‹ {}", lang.t("My issues")),
                FontRole::Text,
                13.0,
                700,
                p.accent_ink,
                None,
                Some(Target::Back),
            );
            let main = detail(&mut b, state, lang, 6.0, y + 34.0, w - 12.0);
            people(&mut b, state, lang, 14.0, main + 8.0, w - 28.0)
        }
        (View::Issues, false) => {
            let list = inbox(&mut b, state, lang, 14.0, y, w - 28.0);
            what_if(&mut b, state, lang, 14.0, list + 12.0, w - 28.0)
        }
    };
    Layout {
        nodes: b.nodes,
        actions: b.actions,
        content_height: bottom + scroll + 24.0,
        field,
    }
}

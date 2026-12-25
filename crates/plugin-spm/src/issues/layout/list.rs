//! Issue queue chips, list rows, and narrow inbox.

use super::*;

fn visible_items(state: &State) -> Vec<&IssueItem> {
    let Some(list) = &state.list else {
        return vec![];
    };
    list.items
        .iter()
        .filter(|i| state.queue.is_none_or(|q| i.queues.contains(&q)))
        .collect()
}

fn queue_chips(b: &mut B<'_>, state: &State, lang: Lang, x0: f32, mut y: f32, w: f32) -> f32 {
    let (Some(list), Some(readiness)) = (&state.list, &state.readiness) else {
        return y;
    };
    let mut x = x0;
    for (i, chip) in crate::issues::queue_chips(lang, &list.queue_counts, readiness.next_gate)
        .iter()
        .enumerate()
    {
        let text = format!("{} {}", chip.label, chip.count);
        let cw = b.fitter.width(&text, 12.0, 700) + 26.0;
        if x + cw > x0 + w {
            x = x0;
            y += 30.0;
        }
        pill(
            b,
            &format!("queue:{i}"),
            x,
            y,
            &text,
            state.queue == Some(chip.queue),
            Target::Queue(Some(chip.queue)),
        );
        x += cw + 6.0;
    }
    y + 34.0
}

/// One list row: type tag, id and flag word, the title, then owner, status and due date.
fn item_row(b: &mut B<'_>, item: &IssueItem, selected: bool, lang: Lang, x: f32, y: f32, w: f32) {
    let p = *b.p;
    let key = format!("item:{}", item.id);
    let (flag_text, flag_tone) = flag(item, lang, &p);
    b.node(
        &key,
        r(x, y, w, 64.0),
        "listitem",
        format!(
            "{} {} {}, {flag_text}, {}",
            lang.kind(item.kind),
            item.id,
            item.title,
            meta(item, lang)
        ),
        String::new(),
        FontRole::Text,
        13.0,
        400,
        p.primary,
        Some(if selected { p.selected } else { p.card }),
        Some(Target::Select(item.id.clone())),
    );
    let tone = kind_tone(item.kind, &p);
    let kind_text = lang.kind(item.kind);
    let kind_w = b.fitter.width(kind_text, 11.0, 700) + 4.0;
    let id_x = x + 8.0 + kind_w + 4.0;
    let fw = (b.fitter.width(&flag_text, 12.0, 700) + 14.0).min(w * 0.5);
    let id_w = (x + w - fw - 8.0 - id_x).clamp(0.0, 80.0);
    b.node(
        &format!("{key}:kind"),
        r(x + 8.0, y + 6.0, kind_w, 18.0),
        "text",
        kind_text.into(),
        kind_text.into(),
        FontRole::Display,
        11.0,
        700,
        tone,
        None,
        None,
    );
    b.label(
        &format!("{key}:id"),
        r(id_x, y + 4.0, id_w, 22.0),
        item.id.clone(),
        p.primary,
        15.0,
        FontRole::Display,
    );
    b.node(
        &format!("{key}:flag"),
        r(x + w - fw - 4.0, y + 5.0, fw, 20.0),
        "text",
        flag_text.clone(),
        flag_text,
        FontRole::Text,
        12.0,
        700,
        flag_tone,
        None,
        None,
    );
    b.label(
        &format!("{key}:title"),
        r(x + 2.0, y + 24.0, w - 4.0, 18.0),
        item.title.clone(),
        p.primary,
        13.0,
        FontRole::PaperBody,
    );
    b.label(
        &format!("{key}:meta"),
        r(x + 2.0, y + 43.0, w - 4.0, 16.0),
        meta(item, lang),
        p.secondary,
        11.0,
        FontRole::Text,
    );
}

pub(super) fn issue_list(b: &mut B<'_>, state: &State, lang: Lang, x: f32, y: f32, w: f32) -> f32 {
    let mut y = queue_chips(b, state, lang, x + 14.0, y + 8.0, w - 20.0);
    for item in visible_items(state) {
        item_row(
            b,
            item,
            state.selected.as_deref() == Some(item.id.as_str()),
            lang,
            x + 10.0,
            y,
            w - 16.0,
        );
        y += 68.0;
    }
    y
}

/// The narrow inbox: one group per queue, each item in the first group it belongs to.
pub(super) fn inbox(b: &mut B<'_>, state: &State, lang: Lang, x: f32, mut y: f32, w: f32) -> f32 {
    let (Some(list), Some(readiness)) = (&state.list, &state.readiness) else {
        return y;
    };
    let mut shown = BTreeSet::new();
    for chip in crate::issues::queue_chips(lang, &list.queue_counts, readiness.next_gate) {
        let items: Vec<&IssueItem> = list
            .items
            .iter()
            .filter(|i| i.queues.contains(&chip.queue) && !shown.contains(&i.id))
            .collect();
        if items.is_empty() {
            continue;
        }
        heading(
            b,
            &format!("group:{:?}", chip.queue),
            x,
            y + 4.0,
            w,
            &chip.label,
            &items.len().to_string(),
        );
        y += 28.0;
        for item in items {
            shown.insert(item.id.clone());
            item_row(b, item, false, lang, x, y, w);
            y += 68.0;
        }
    }
    if shown.is_empty() {
        b.label(
            "inbox:empty",
            r(x, y, w, 24.0),
            lang.t("Nothing needs you right now").into(),
            b.p.secondary,
            13.0,
            FontRole::Text,
        );
        y += 28.0;
    }
    y
}

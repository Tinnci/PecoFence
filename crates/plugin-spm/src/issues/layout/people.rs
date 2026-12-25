//! People sidebar and what-if simulation card.

use super::*;

pub(super) fn people(b: &mut B<'_>, state: &State, lang: Lang, x: f32, y: f32, w: f32) -> f32 {
    let p = *b.p;
    let Some(d) = &state.detail else {
        return what_if(b, state, lang, x, y + 8.0, w);
    };
    let mut y = y + 8.0;
    heading(b, "people", x, y, w, lang.t("PDT and related people"), "");
    y += 26.0;
    for (i, person) in d.people.iter().enumerate() {
        let relations = person
            .relations
            .iter()
            .map(|r| lang.relation(*r))
            .collect::<Vec<_>>()
            .join(" · ");
        let handles = person
            .handles
            .iter()
            .map(|h| format!("{} {}", source_name(h.source), h.value))
            .collect::<Vec<_>>()
            .join("  ");
        b.node(
            &format!("person:{i}"),
            r(x, y, w, 62.0),
            "listitem",
            format!(
                "{} {} {relations} {handles}",
                person.display_name,
                person.title.clone().unwrap_or_default()
            ),
            String::new(),
            FontRole::Text,
            12.0,
            400,
            p.primary,
            Some(p.card),
            None,
        );
        let name_w = (b.fitter.width(&person.display_name, 14.0, 400) + 4.0).min(w * 0.5);
        let rel_x = x + 4.0 + name_w + 6.0;
        let rel_w = (x + w - 4.0 - rel_x).max(0.0);
        b.label(
            &format!("person:{i}:name"),
            r(x + 4.0, y + 3.0, name_w, 20.0),
            person.display_name.clone(),
            p.primary,
            14.0,
            FontRole::Text,
        );
        b.node(
            &format!("person:{i}:rel"),
            r(rel_x, y + 4.0, rel_w, 18.0),
            "text",
            relations.clone(),
            relations,
            FontRole::Text,
            11.0,
            700,
            p.accent_ink,
            None,
            None,
        );
        b.label(
            &format!("person:{i}:title"),
            r(x + 4.0, y + 23.0, w - 8.0, 16.0),
            person.title.clone().unwrap_or_default(),
            p.secondary,
            11.0,
            FontRole::Text,
        );
        b.label(
            &format!("person:{i}:handles"),
            r(x + 4.0, y + 40.0, w - 8.0, 16.0),
            handles,
            p.secondary,
            11.0,
            FontRole::Text,
        );
        y += 66.0;
    }
    if !d.who_to_ask.is_empty() {
        y += 6.0;
        heading(b, "who", x, y, w, lang.t("Who else to ask"), "");
        y += 26.0;
        for (i, who) in d.who_to_ask.iter().enumerate() {
            let reasons = who
                .reasons
                .iter()
                .map(|r| lang.reason_kind(*r))
                .collect::<Vec<_>>()
                .join(" · ");
            let score = format!("{:.2}", who.score);
            b.node(
                &format!("who:{i}"),
                r(x, y, w, 46.0),
                "listitem",
                format!(
                    "{} {reasons}, {} {score}",
                    who.person.display_name,
                    lang.t("rank score, not a confidence")
                ),
                String::new(),
                FontRole::Text,
                12.0,
                400,
                p.primary,
                None,
                None,
            );
            b.label(
                &format!("who:{i}:name"),
                r(x + 4.0, y + 2.0, w - 60.0, 20.0),
                who.person.display_name.clone(),
                p.primary,
                13.0,
                FontRole::Text,
            );
            b.label(
                &format!("who:{i}:score"),
                r(x + w - 54.0, y + 2.0, 52.0, 20.0),
                score,
                p.accent_ink,
                14.0,
                FontRole::Display,
            );
            b.label(
                &format!("who:{i}:why"),
                r(x + 4.0, y + 22.0, w - 8.0, 18.0),
                reasons,
                p.secondary,
                11.0,
                FontRole::Text,
            );
            y += 50.0;
        }
    }
    what_if(b, state, lang, x, y + 10.0, w)
}

/// The path to the gate, as numbered steps with the DI left after each.
pub(super) fn what_if(b: &mut B<'_>, state: &State, lang: Lang, x: f32, mut y: f32, w: f32) -> f32 {
    let p = *b.p;
    let Some(plan) = &state.what_if else {
        return y;
    };
    let view = crate::issues::what_if_view(lang, plan);
    heading(
        b,
        "whatif",
        x,
        y,
        w,
        &format!(
            "{} {}",
            lang.t("Shortest path to"),
            crate::issues::gate_name(plan.gate)
        ),
        &format!("{} · {}", view.start, view.threshold),
    );
    y += 26.0;
    for line in &view.lines {
        let k = format!("whatif:{}", line.index);
        b.node(
            &k,
            r(x, y, w, 40.0),
            "listitem",
            format!(
                "{} {} {} {} {} {}",
                line.index, line.item, line.severity, line.reduction, line.di_after, line.effort
            ),
            String::new(),
            FontRole::Text,
            12.0,
            400,
            p.primary,
            Some(p.card),
            None,
        );
        b.label(
            &format!("{k}:item"),
            r(x + 4.0, y + 2.0, w * 0.6, 20.0),
            format!("{}. {} {}", line.index, line.item, line.severity),
            p.primary,
            13.0,
            FontRole::Text,
        );
        b.label(
            &format!("{k}:effort"),
            r(x + 4.0, y + 20.0, w * 0.6, 18.0),
            line.effort.clone(),
            p.secondary,
            11.0,
            FontRole::Text,
        );
        let after = format!("{} → {}", line.reduction, line.di_after);
        let dw = b
            .fitter
            .with_font(FontRole::Display)
            .width(&after, 15.0, 700)
            + 14.0;
        b.node(
            &format!("{k}:after"),
            r(x + w - dw - 2.0, y + 8.0, dw, 24.0),
            "text",
            after.clone(),
            after,
            FontRole::Display,
            15.0,
            700,
            p.success,
            None,
            None,
        );
        y += 44.0;
    }
    let mut summary = view.summary.to_string();
    if let Some(note) = &view.unknown_effort_note {
        summary.push_str(" · ");
        summary.push_str(note);
    }
    b.label(
        "whatif:summary",
        r(x, y, w, 20.0),
        format!(
            "{} {summary}",
            if plan.reaches_threshold { "✓" } else { "×" }
        ),
        if plan.reaches_threshold {
            p.success
        } else {
            p.danger
        },
        12.0,
        FontRole::Text,
    );
    y + 24.0
}

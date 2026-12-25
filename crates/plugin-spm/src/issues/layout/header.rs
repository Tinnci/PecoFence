//! Header, search field, phase strip, and gate readiness.

use super::*;

/// Search field, IPD phase strip (wide) and the gate readiness. Returns the field rectangle.
pub(super) fn header(b: &mut B<'_>, state: &State, lang: Lang, w: f32, wide: bool) -> RectDip {
    let p = *b.p;
    let field_w = if wide { 360.0 } else { w - 28.0 };
    let field = r(14.0, 6.0, field_w, 30.0);
    b.node(
        "find",
        field,
        "searchbox",
        lang.t("Search issues, messages or people").into(),
        if state.query.is_empty() {
            format!("⌕  {}", lang.t("Search issues, messages or people"))
        } else {
            format!("⌕  {}", state.query)
        },
        FontRole::Text,
        13.0,
        400,
        if state.query.is_empty() {
            p.secondary
        } else {
            p.primary
        },
        Some(p.card),
        Some(Target::Find),
    );
    let Some(readiness) = &state.readiness else {
        b.label(
            "loading",
            r(14.0, 44.0, w - 28.0, 24.0),
            lang.t("Loading issues…").into(),
            p.secondary,
            12.0,
            FontRole::Text,
        );
        return field;
    };
    let view = crate::issues::readiness_view(lang, readiness);
    if wide {
        // The phase strip: the current gate is filled and named "current", never colour alone.
        let cells = crate::issues::phase_strip(lang, &readiness.track);
        let room = w - 14.0 - (14.0 + field_w + 16.0);
        let cell_w = (room / cells.len().max(1) as f32 - 4.0).clamp(40.0, 104.0);
        let mut x = w - 14.0 - cells.len() as f32 * (cell_w + 4.0);
        for (i, c) in cells.iter().enumerate() {
            b.node(
                &format!("phase:{i}"),
                r(x, 6.0, cell_w, 30.0),
                "listitem",
                format!("{} {} {}", c.phase, c.gate, c.state),
                format!("{} {}", c.phase, c.gate),
                FontRole::Text,
                12.0,
                if c.current { 700 } else { 400 },
                if c.current { p.accent_on_ink } else { p.primary },
                Some(if c.current { p.accent } else { p.card }),
                None,
            );
            x += cell_w + 4.0;
        }
    }
    // Readiness: gate and date, DI against its threshold, each criterion's word, the verdict.
    let y = 44.0;
    let h = if wide { 58.0 } else { 56.0 };
    b.node(
        "gate",
        r(14.0, y, w - 28.0, h),
        "group",
        format!("{} {} {}", view.gate, view.di_text, view.verdict),
        String::new(),
        FontRole::Text,
        12.0,
        400,
        p.primary,
        Some(p.card),
        None,
    );
    let due = readiness
        .next_gate_due
        .map(|d| d.format("%m-%d").to_string())
        .unwrap_or_default();
    let verdict_w = 110.0;
    let verdict_x = w - 24.0 - verdict_w;
    let stacked = !wide && w < 520.0;
    let di_tone = if view.di > view.threshold {
        p.danger
    } else {
        p.success
    };
    let (name_rect, title_rect, di_rect, bar_x, bar_y, bar_w, bar_h, tick_y, tick_h, verdict_y, verdict_h) =
        if stacked {
            let name_w = (verdict_x - 32.0).clamp(60.0, 170.0);
            let di_x = 200.0;
            let di_w = (w - 24.0 - di_x).clamp(80.0, 170.0);
            let bw = (w - 24.0 - di_x).clamp(60.0, 118.0);
            (
                r(24.0, y + 5.0, name_w, 18.0),
                r(24.0, y + 25.0, 170.0, 24.0),
                r(di_x, y + 24.0, di_w, 20.0),
                di_x,
                y + 46.0,
                bw,
                5.0,
                y + 43.0,
                11.0,
                y + 4.0,
                20.0,
            )
        } else {
            (
                r(24.0, y + 6.0, 170.0, 18.0),
                r(24.0, y + 24.0, 170.0, 26.0),
                r(200.0, y + 8.0, 130.0, 28.0),
                206.0,
                y + 40.0,
                118.0,
                6.0,
                y + 36.0,
                14.0,
                y + 16.0,
                26.0,
            )
        };
    b.label(
        "gate:name",
        name_rect,
        lang.t("Next gate").into(),
        p.secondary,
        11.0,
        FontRole::Display,
    );
    b.node(
        "gate:title",
        title_rect,
        "text",
        format!("{} {due}", view.gate),
        format!("{} · {due}", view.gate),
        FontRole::Display,
        18.0,
        700,
        p.primary,
        None,
        None,
    );
    b.node(
        "gate:di",
        di_rect,
        "text",
        view.di_text.clone(),
        view.di_text.clone(),
        FontRole::Display,
        if stacked { 16.0 } else { 20.0 },
        700,
        di_tone,
        None,
        None,
    );
    // The DI bar: value fill and a threshold tick, both fractions of the larger number.
    b.node(
        "gate:bar",
        r(bar_x, bar_y, bar_w, bar_h),
        "decoration",
        String::new(),
        String::new(),
        FontRole::Text,
        11.0,
        400,
        p.primary,
        Some(p.rule),
        None,
    );
    b.node(
        "gate:fill",
        r(
            bar_x,
            bar_y,
            bar_w * (view.bar_value as f32).clamp(0.0, 1.0),
            bar_h,
        ),
        "decoration",
        String::new(),
        String::new(),
        FontRole::Text,
        11.0,
        400,
        p.primary,
        Some(di_tone),
        None,
    );
    b.node(
        "gate:tick",
        r(
            bar_x + bar_w * (view.bar_threshold as f32).clamp(0.0, 1.0) - 1.0,
            tick_y,
            2.0,
            tick_h,
        ),
        "decoration",
        String::new(),
        String::new(),
        FontRole::Text,
        11.0,
        400,
        p.primary,
        Some(p.primary),
        None,
    );
    b.node(
        "gate:verdict",
        r(verdict_x, verdict_y, verdict_w, verdict_h),
        "status",
        view.verdict.into(),
        format!(
            "{} {}",
            if readiness.ready { "✓" } else { "×" },
            view.verdict
        ),
        FontRole::Text,
        13.0,
        700,
        if readiness.ready { p.success } else { p.danger },
        None,
        None,
    );
    if wide {
        // Failing criteria first; each shows value, threshold and a pass word.
        let mut x = 344.0;
        let mut criteria: Vec<_> = view.criteria.iter().collect();
        criteria.sort_by_key(|c| c.pass);
        for (i, c) in criteria.iter().enumerate() {
            let text = format!("{} {}", if c.pass { "✓" } else { "×" }, c.label);
            let cw = b.fitter.width(&text, 12.0, 400) + 16.0;
            if x + cw > w - 24.0 - verdict_w {
                break;
            }
            b.node(
                &format!("criterion:{i}"),
                r(x, y + 17.0, cw, 24.0),
                "text",
                format!("{} {} / {} {}", c.label, c.value, c.threshold, c.pass_word),
                text,
                FontRole::Text,
                12.0,
                if c.pass { 400 } else { 700 },
                if c.pass { p.secondary } else { p.danger },
                None,
                None,
            );
            x += cw + 4.0;
        }
    }
    field
}

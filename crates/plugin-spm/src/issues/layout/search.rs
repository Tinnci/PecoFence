//! Search results and suggestion sidebar.

use super::*;

pub(super) fn search(b: &mut B<'_>, state: &State, lang: Lang, x: f32, y: f32, w: f32) -> f32 {
    let p = *b.p;
    let mut y = y + 8.0;
    let mut cx = x;
    for (i, mode) in [
        SearchMode::Lexical,
        SearchMode::Semantic,
        SearchMode::Hybrid,
    ]
    .into_iter()
    .enumerate()
    {
        cx += pill(
            b,
            &format!("mode:{i}"),
            cx,
            y,
            lang.search_mode(mode),
            state.mode == mode,
            Target::Mode(mode),
        ) + 4.0;
    }
    cx += 14.0;
    for (i, scope) in [
        SearchScope::All,
        SearchScope::Issues,
        SearchScope::Messages,
        SearchScope::People,
        SearchScope::Changes,
    ]
    .into_iter()
    .enumerate()
    {
        let label = lang.search_scope(scope);
        let pw = b.fitter.width(label, 12.0, 700) + 26.0;
        if cx + pw > x + w {
            cx = x;
            y += 30.0;
        }
        cx += pill(
            b,
            &format!("scope:{i}"),
            cx,
            y,
            label,
            state.scope == scope,
            Target::Scope(scope),
        ) + 4.0;
    }
    y += 34.0;
    let Some(found) = &state.search else {
        b.label(
            "search:hint",
            r(x, y, w, 22.0),
            lang.t("Type a question; words and meaning both count")
                .into(),
            p.secondary,
            12.0,
            FontRole::Text,
        );
        return y + 26.0;
    };
    if let Some(notice) = found
        .fallback
        .as_ref()
        .and_then(|f| crate::issues::fallback_notice(lang, f))
    {
        y += 4.0 + text_lines(b, "search:fallback", x, y, w, &notice, 2);
    }
    if found.results.is_empty() {
        b.label(
            "search:none",
            r(x, y, w, 22.0),
            lang.t("No results").into(),
            p.secondary,
            12.0,
            FontRole::Text,
        );
        y += 26.0;
    }
    for (i, result) in found.results.iter().enumerate() {
        y = search_row(b, result, i, lang, x, y, w) + 6.0;
    }
    b.label(
        "search:rule",
        r(x, y + 4.0, w, 34.0),
        lang.t("Ranking fuses word and meaning ranks; similar means related, not the same")
            .into(),
        p.secondary,
        11.0,
        FontRole::Text,
    );
    y + 40.0
}

fn search_row(
    b: &mut B<'_>,
    result: &SearchResult,
    i: usize,
    lang: Lang,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let p = *b.p;
    let key = format!("result:{i}");
    let opens = match result.kind {
        SearchKind::Issue => Some(result.id.clone()),
        _ => result.linked_issue.clone(),
    };
    let channels = result
        .channels
        .iter()
        .map(|c| lang.channel(*c))
        .collect::<Vec<_>>()
        .join(" + ");
    let why = result
        .why
        .iter()
        .map(|w| lang.search_why(*w))
        .collect::<Vec<_>>()
        .join(" · ");
    let similarity = result
        .semantic
        .as_ref()
        .map(|s| crate::issues::similarity_text(lang, s.similarity));
    b.node(
        &key,
        r(x, y, w, 70.0),
        if opens.is_some() { "link" } else { "listitem" },
        format!(
            "{} {} {}, {}, {why}, {channels}{}",
            lang.search_kind(result.kind),
            result.id,
            result.title,
            result.snippet,
            similarity
                .as_deref()
                .map(|s| format!(", {s}"))
                .unwrap_or_default()
        ),
        String::new(),
        FontRole::Text,
        12.0,
        400,
        p.primary,
        Some(p.card),
        opens.map(Target::Select),
    );
    b.node(
        &format!("{key}:kind"),
        r(x + 4.0, y + 4.0, 70.0, 20.0),
        "text",
        lang.search_kind(result.kind).into(),
        lang.search_kind(result.kind).into(),
        FontRole::Display,
        11.0,
        700,
        p.secondary,
        None,
        None,
    );
    b.label(
        &format!("{key}:title"),
        r(x + 70.0, y + 3.0, w - 230.0, 22.0),
        format!("{}  {}", result.id, result.title),
        p.primary,
        13.0,
        FontRole::Text,
    );
    b.node(
        &format!("{key}:channels"),
        r(x + w - 156.0, y + 4.0, 152.0, 20.0),
        "text",
        channels.clone(),
        channels,
        FontRole::Text,
        11.0,
        700,
        p.accent_ink,
        None,
        None,
    );
    // The snippet: word hits underlined solid, the meaning-matched segment dotted.
    let segments = crate::issues::highlight(
        &result.snippet,
        result
            .lexical
            .as_ref()
            .map(|l| l.spans.as_slice())
            .unwrap_or(&[]),
        result.semantic.as_ref().and_then(|s| s.span.as_ref()),
    );
    let body = b.fitter.with_font(FontRole::PaperBody);
    let mut sx = x + 10.0;
    let limit = x + w - 10.0;
    for (j, seg) in segments.iter().enumerate() {
        let sw = body.width(&seg.text, 13.0, 400);
        if sx + sw > limit {
            b.label(
                &format!("{key}:more"),
                r(sx - 6.0, y + 26.0, 24.0, 20.0),
                "…".into(),
                p.secondary,
                13.0,
                FontRole::PaperBody,
            );
            break;
        }
        b.label(
            &format!("{key}:seg:{j}"),
            r(sx - 6.0, y + 26.0, sw + 12.0, 20.0),
            seg.text.clone(),
            p.primary,
            13.0,
            FontRole::PaperBody,
        );
        match seg.mark {
            Mark::Plain => {}
            Mark::Lexical => b.node(
                &format!("{key}:lex:{j}"),
                r(sx, y + 45.0, sw, 2.0),
                "decoration",
                String::new(),
                String::new(),
                FontRole::Text,
                11.0,
                400,
                p.primary,
                Some(p.accent),
                None,
            ),
            Mark::Semantic => {
                let mut dx = 0.0;
                let mut k = 0;
                while dx + 2.0 <= sw {
                    b.node(
                        &format!("{key}:sem:{j}:{k}"),
                        r(sx + dx, y + 45.0, 2.0, 2.0),
                        "decoration",
                        String::new(),
                        String::new(),
                        FontRole::Text,
                        11.0,
                        400,
                        p.primary,
                        Some(p.accent_ink),
                        None,
                    );
                    dx += 4.0;
                    k += 1;
                }
            }
        }
        sx += sw;
    }
    let foot = match &similarity {
        Some(s) => format!("{why} · {s}"),
        None => why,
    };
    b.label(
        &format!("{key}:why"),
        r(x + 4.0, y + 48.0, w - 8.0, 18.0),
        foot,
        p.secondary,
        11.0,
        FontRole::Text,
    );
    y + 70.0
}

/// Suggestions for the open issue. Judging records a local decision; it never auto-applies.
pub(super) fn suggestions(b: &mut B<'_>, state: &State, lang: Lang, x: f32, y: f32, w: f32) -> f32 {
    let p = *b.p;
    let Some(d) = &state.detail else {
        return what_if(b, state, lang, x, y + 8.0, w);
    };
    let mut y = y + 8.0;
    heading(
        b,
        "suggest",
        x,
        y,
        w,
        &format!("{} {}", lang.t("Suggestions for"), d.item.id),
        &crate::issues::dismissed_note(lang, d.suggestions_dismissed).unwrap_or_default(),
    );
    y += 28.0;
    for (i, s) in d.suggestions.iter().enumerate() {
        let key = format!("suggestion:{i}");
        let origin = match (s.similarity, s.origin) {
            (Some(sim), _) => format!("{} {:.2}", lang.t("similarity"), sim),
            (None, SuggestionOrigin::Rule) => lang.t("IPD rule").into(),
            (None, SuggestionOrigin::PeopleWho) => "people who".into(),
            (None, _) => lang.t("Same module and time").into(),
        };
        let judged = s.object_key.is_some();
        let h = if judged { 92.0 } else { 62.0 };
        b.node(
            &key,
            r(x, y, w, h),
            "group",
            format!("{} {} {origin}", lang.suggestion_kind(s.kind), s.title),
            String::new(),
            FontRole::Text,
            12.0,
            400,
            p.primary,
            Some(p.card),
            None,
        );
        b.node(
            &format!("{key}:kind"),
            r(x + 4.0, y + 4.0, w * 0.55, 18.0),
            "text",
            lang.suggestion_kind(s.kind).into(),
            lang.suggestion_kind(s.kind).into(),
            FontRole::Display,
            11.0,
            700,
            p.accent_ink,
            None,
            None,
        );
        b.label(
            &format!("{key}:origin"),
            r(x + w * 0.55, y + 4.0, w * 0.45 - 4.0, 18.0),
            origin,
            p.secondary,
            11.0,
            FontRole::Text,
        );
        let lines = text_lines(
            b,
            &format!("{key}:title"),
            x + 2.0,
            y + 24.0,
            w - 4.0,
            &s.title,
            2,
        );
        if judged {
            let mut bx = x + 6.0;
            for (verdict, label) in [
                (SuggestionVerdict::Accept, lang.t("Accept")),
                (SuggestionVerdict::Dismiss, lang.t("Dismiss")),
            ] {
                let bw = b.fitter.width(label, 12.0, 700) + 24.0;
                b.node(
                    &format!("{key}:{verdict:?}"),
                    r(bx, y + 28.0 + lines, bw, 26.0),
                    "button",
                    format!("{label} {}", s.title),
                    label.into(),
                    FontRole::Text,
                    12.0,
                    if verdict == SuggestionVerdict::Accept {
                        700
                    } else {
                        400
                    },
                    if verdict == SuggestionVerdict::Accept {
                        p.accent_on_ink
                    } else {
                        p.primary
                    },
                    Some(if verdict == SuggestionVerdict::Accept {
                        p.accent
                    } else {
                        p.base
                    }),
                    Some(Target::Suggestion(i, verdict)),
                );
                bx += bw + 6.0;
            }
        }
        y += h.max(30.0 + lines + if judged { 34.0 } else { 4.0 }) + 6.0;
    }
    b.label(
        "suggest:rule",
        r(x, y, w, 34.0),
        lang.t("Suggestions are proposals: nothing is linked or changed until you accept")
            .into(),
        p.secondary,
        11.0,
        FontRole::Text,
    );
    what_if(b, state, lang, x, y + 44.0, w)
}

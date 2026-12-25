//! Issue detail pane, proposals, and message thread.

use super::*;

pub(super) fn detail(b: &mut B<'_>, state: &State, lang: Lang, x: f32, y: f32, w: f32) -> f32 {
    let p = *b.p;
    let Some(d) = &state.detail else {
        b.label(
            "detail:empty",
            r(x + 8.0, y + 10.0, w - 16.0, 24.0),
            lang.t(if state.selected.is_some() {
                "Loading issues…"
            } else {
                "Select an issue"
            })
            .into(),
            p.secondary,
            13.0,
            FontRole::Text,
        );
        return y + 40.0;
    };
    let item = &d.item;
    let mut y = y + 8.0;
    let idw = b
        .fitter
        .with_font(FontRole::Display)
        .width(&item.id, 24.0, 700)
        + 16.0;
    b.node(
        "detail:id",
        r(x + 8.0, y, idw, 34.0),
        "heading",
        format!("{} {}", item.id, item.title),
        item.id.clone(),
        FontRole::Display,
        24.0,
        700,
        p.primary,
        None,
        None,
    );
    let title = wrap(
        &b.fitter.with_font(FontRole::Serif),
        &item.title,
        18.0,
        w - idw - 32.0,
        2,
    );
    for (i, line) in title.iter().enumerate() {
        b.label(
            &format!("detail:title:{i}"),
            r(
                x + idw + 8.0,
                y + 5.0 + i as f32 * 24.0,
                w - idw - 16.0,
                24.0,
            ),
            line.clone(),
            p.primary,
            18.0,
            FontRole::Serif,
        );
    }
    y += 10.0 + 24.0 * title.len().max(1) as f32 + 6.0;
    // Facts as chips: type and trace, status, severity, owner, the gate this blocks, conflicts.
    let mut chips = vec![(lang.kind(item.kind).to_string(), kind_tone(item.kind, &p))];
    if let Some(trace) = &item.trace
        && !trace.parents.is_empty()
    {
        chips.push((
            format!("{} {}", lang.t("Trace"), trace.parents.join(" / ")),
            p.secondary,
        ));
    }
    chips.push((item.status.clone(), p.primary));
    if let Some(s) = item.severity {
        chips.push((
            format!("{} {}", lang.t("Severity"), lang.severity(s)),
            p.danger,
        ));
    }
    if let Some(due) = item.due_at {
        chips.push((
            format!("{} {}", lang.t("Due"), due.format("%m-%d")),
            p.secondary,
        ));
    }
    if item.blocks_gate.is_some() || d.gate_impact.di_contribution > 0.0 {
        chips.push((
            format!(
                "{} {} · DI +{}",
                lang.t("Affects"),
                crate::issues::gate_name(d.gate_impact.next_gate),
                crate::issues::number(d.gate_impact.di_contribution)
            ),
            p.danger,
        ));
    }
    if let Some(c) = &item.conflict {
        chips.push((
            format!(
                "⇄ {} {} · {} {}",
                source_name(c.first.source),
                c.first.value,
                source_name(c.second.source),
                c.second.value
            ),
            p.warning,
        ));
    } else if item.owner.is_none() {
        chips.push((format!("? {}", lang.t("Owner unconfirmed")), p.warning));
    }
    let mut cx = x + 8.0;
    for (i, (text, tone)) in chips.iter().enumerate() {
        let cw = b.fitter.width(text, 12.0, 700) + 18.0;
        if cx + cw > x + w {
            cx = x + 8.0;
            y += 28.0;
        }
        b.node(
            &format!("detail:chip:{i}"),
            r(cx, y, cw, 24.0),
            "text",
            text.clone(),
            text.clone(),
            FontRole::Text,
            12.0,
            700,
            *tone,
            Some(p.card),
            None,
        );
        cx += cw + 6.0;
    }
    y += 34.0;
    if let Some(strip) = crate::issues::suggestion_strip(lang, d) {
        b.node(
            "detail:suggest",
            r(x + 8.0, y, w - 16.0, 30.0),
            "link",
            strip.clone(),
            format!("✦ {strip} ›"),
            FontRole::Text,
            12.0,
            700,
            p.accent_ink,
            Some(p.chip),
            Some(Target::View(View::Search)),
        );
        y += 38.0;
    }
    if let Some(notice) = &state.notice {
        y += 2.0 + text_lines(b, "detail:notice", x + 8.0, y, w - 16.0, notice, 2);
    }
    for (i, proposal) in d.proposals.iter().enumerate() {
        y = proposal_card(b, proposal, i, lang, x + 8.0, y, w - 16.0) + 8.0;
    }
    if d.proposals_rejected > 0 || d.proposals_truncated {
        let mut note = vec![];
        if d.proposals_rejected > 0 {
            note.push(if lang.zh {
                format!("已否认 {} 条分配", d.proposals_rejected)
            } else {
                format!("{} assignments rejected", d.proposals_rejected)
            });
        }
        if d.proposals_truncated {
            note.push(lang.t("Some assignments were not read").into());
        }
        b.label(
            "detail:proposal-note",
            r(x + 8.0, y, w - 16.0, 18.0),
            note.join(" · "),
            p.secondary,
            12.0,
            FontRole::Text,
        );
        y += 24.0;
    }
    heading(
        b,
        "messages",
        x + 8.0,
        y,
        w - 16.0,
        lang.t("Lark discussion"),
        &d.messages.len().to_string(),
    );
    y += 28.0;
    for (i, m) in d.messages.iter().enumerate() {
        y = message(b, d, m, i, lang, x + 8.0, y, w - 16.0) + 6.0;
    }
    y
}

fn proposal_card(
    b: &mut B<'_>,
    proposal: &AssignmentProposal,
    i: usize,
    lang: Lang,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let p = *b.p;
    let key = format!("proposal:{i}");
    let pending = proposal.status == ProposalStatus::Proposed;
    let h = if pending { 112.0 } else { 80.0 };
    b.node(
        &key,
        r(x, y, w, h),
        "group",
        format!(
            "{} {} {}",
            lang.t("Assignment from Lark"),
            proposal.assignee,
            lang.proposal_status(proposal.status)
        ),
        String::new(),
        FontRole::Text,
        12.0,
        400,
        p.primary,
        Some(p.chip),
        None,
    );
    b.node(
        &format!("{key}:edge"),
        r(x, y, 3.0, h),
        "decoration",
        String::new(),
        String::new(),
        FontRole::Text,
        11.0,
        400,
        p.primary,
        Some(p.accent),
        None,
    );
    b.node(
        &format!("{key}:head"),
        r(x + 10.0, y + 6.0, w - 20.0, 18.0),
        "heading",
        String::new(),
        format!(
            "{} · {}",
            lang.t("Assignment from Lark"),
            lang.proposal_status(proposal.status)
        ),
        FontRole::Display,
        12.0,
        700,
        p.accent_ink,
        None,
        None,
    );
    let who = match &proposal.statement_author {
        Some(author) => format!(
            "{} {} {} · {}",
            proposal.assignee,
            lang.t("assigned by"),
            author,
            lang.basis(proposal.basis)
        ),
        None => format!("{} · {}", proposal.assignee, lang.basis(proposal.basis)),
    };
    b.label(
        &format!("{key}:who"),
        r(x + 10.0, y + 26.0, w - 20.0, 22.0),
        who,
        p.primary,
        14.0,
        FontRole::PaperBody,
    );
    let standing = format!(
        "{} {} · {} {} · {} {}",
        lang.t("Authority"),
        lang.standing(proposal.authority),
        lang.t("Acceptance"),
        lang.standing(proposal.acceptance),
        lang.t("Evidence"),
        proposal.evidence.len()
    );
    b.label(
        &format!("{key}:standing"),
        r(x + 10.0, y + 48.0, w - 20.0, 18.0),
        standing,
        p.secondary,
        12.0,
        FontRole::Text,
    );
    if pending {
        let mut bx = x + 10.0;
        for action in PROPOSAL_ACTIONS {
            let text = action.label(lang);
            let bw = b.fitter.width(text, 12.0, 700) + 24.0;
            let primary = action == ProposalAction::ConfirmMeegle;
            b.node(
                &format!("{key}:{action:?}"),
                r(bx, y + 74.0, bw, 28.0),
                "button",
                text.into(),
                text.into(),
                FontRole::Text,
                12.0,
                if primary { 700 } else { 400 },
                if primary { p.accent_on_ink } else { p.primary },
                Some(if primary { p.accent } else { p.base }),
                Some(Target::Proposal(proposal.id.clone(), action)),
            );
            bx += bw + 6.0;
        }
    } else if let Some(at) = proposal.reviewed_at {
        b.label(
            &format!("{key}:reviewed"),
            r(x + 10.0, y + 58.0, w - 20.0, 18.0),
            format!(
                "✓ {} {}",
                lang.proposal_status(proposal.status),
                at.format("%m-%d %H:%M")
            ),
            p.success,
            12.0,
            FontRole::Text,
        );
    }
    y + h
}

fn message(
    b: &mut B<'_>,
    d: &IssueDetail,
    m: &IssueMessage,
    i: usize,
    lang: Lang,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let p = *b.p;
    let key = format!("message:{i}");
    let indent = if m.reply_to.is_some() { 24.0 } else { 0.0 };
    let (x, w) = (x + indent, w - indent);
    let evidence = d
        .proposals
        .iter()
        .flat_map(|pr| pr.evidence.iter())
        .any(|e| e.record_id == m.record_id);
    let reasons = m
        .reasons
        .iter()
        .map(|r| lang.reason(*r))
        .chain(m.precision.map(|pr| lang.precision(pr)))
        .collect::<Vec<_>>()
        .join(" · ");
    let lines = m
        .excerpt
        .as_deref()
        .map(|e| {
            wrap(
                &b.fitter.with_font(FontRole::PaperBody),
                e,
                13.0,
                w - 24.0,
                4,
            )
        })
        .unwrap_or_default();
    let h = 30.0 + lines.len() as f32 * 19.0 + if m.missing_context { 20.0 } else { 6.0 };
    b.node(
        &key,
        r(x, y, w, h),
        "article",
        format!(
            "{} {}, {}{}",
            m.author,
            m.occurred_at.format("%m-%d %H:%M"),
            reasons,
            m.excerpt
                .as_deref()
                .map(|e| format!(", {e}"))
                .unwrap_or_default()
        ),
        String::new(),
        FontRole::Text,
        12.0,
        400,
        p.primary,
        Some(if evidence { p.card } else { p.base }),
        None,
    );
    let aw = b.fitter.width(&m.author, 13.0, 700) + 14.0;
    b.node(
        &format!("{key}:author"),
        r(x + 6.0, y + 4.0, aw, 22.0),
        "text",
        m.author.clone(),
        m.author.clone(),
        FontRole::Text,
        13.0,
        700,
        p.primary,
        None,
        None,
    );
    b.label(
        &format!("{key}:at"),
        r(x + 6.0 + aw, y + 4.0, 90.0, 22.0),
        m.occurred_at.format("%m-%d %H:%M").to_string(),
        p.secondary,
        12.0,
        FontRole::Text,
    );
    let tag = if evidence {
        format!("{} · {reasons}", lang.t("Evidence"))
    } else {
        reasons
    };
    let tw = (b.fitter.width(&tag, 11.0, 700) + 14.0).min(w * 0.55);
    b.node(
        &format!("{key}:why"),
        r(x + w - tw - 4.0, y + 5.0, tw, 20.0),
        "text",
        tag.clone(),
        tag,
        FontRole::Text,
        11.0,
        700,
        if evidence { p.accent_ink } else { p.secondary },
        None,
        None,
    );
    for (j, line) in lines.iter().enumerate() {
        b.label(
            &format!("{key}:text:{j}"),
            r(x + 6.0, y + 28.0 + j as f32 * 19.0, w - 12.0, 19.0),
            line.clone(),
            p.primary,
            13.0,
            FontRole::PaperBody,
        );
    }
    if m.missing_context {
        b.label(
            &format!("{key}:missing"),
            r(x + 6.0, y + h - 20.0, w - 12.0, 18.0),
            lang.t("Replies to a message that was not stored").into(),
            p.warning,
            11.0,
            FontRole::Text,
        );
    }
    y + h
}

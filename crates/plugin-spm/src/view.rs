//! SPM panel view model, layout, hit-testing, and scene preparation.

use crate::{
    ACTION_BACK_TO_LIST, ACTION_COPY_BRIEFING, ACTION_EXPAND, ACTION_OPEN_BASE, ACTION_REFRESH,
    ACTION_SELECT_BASE, ROW_LOCAL_BASE, board, freshness,
};
use pecofence_plugin_api::design;
use pecofence_plugin_api::scene::{NodeStyle, Scene, SceneNode};
use pecofence_plugin_api::*;
use spm_contracts::{
    Body, DaemonSessionId, Envelope, Event, GateStatus, ProjectQuery, ProjectSnapshot, RecordId,
    Revision,
};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct ViewNode {
    pub id: u64,
    pub rect: RectDip,
    pub role: &'static str,
    pub text: String,
    pub action: Option<u64>,
    pub fill: Option<[f32; 4]>,
    pub foreground: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordPart {
    Row,
    Detail,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordBinding {
    pub record_id: RecordId,
    pub part: RecordPart,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelView {
    pub nodes: Vec<ViewNode>,
    /// Dynamic layout nodes retain complete business identity until host-local IDs are assigned.
    pub records: HashMap<u64, RecordBinding>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnapshotCursor {
    accepted_session: Option<DaemonSessionId>,
    query: Option<ProjectQuery>,
    revision: Option<Revision>,
}

impl SnapshotCursor {
    pub fn for_query(query: ProjectQuery) -> Self {
        Self {
            accepted_session: None,
            query: Some(query),
            revision: None,
        }
    }

    pub fn accept(&mut self, envelope: &Envelope) -> bool {
        let Body::Event(Event::Snapshot(snapshot)) = &envelope.body else {
            return false;
        };
        let Some(subscription) = envelope.subscription_id else {
            return false;
        };
        let _ = subscription;
        if envelope.daemon_session != Some(snapshot.daemon_session)
            || envelope.revision != Some(snapshot.revision)
            || self.query.as_ref().is_some_and(|query| {
                query.project_id != snapshot.project_id
                    || query.delivery_scope_id != snapshot.delivery_scope_id
            })
        {
            return false;
        }
        if self.accepted_session != Some(snapshot.daemon_session) {
            self.accepted_session = Some(snapshot.daemon_session);
            self.revision = None;
        }
        if self
            .revision
            .is_some_and(|revision| snapshot.revision <= revision)
        {
            return false;
        }
        self.revision = Some(snapshot.revision);
        true
    }

    pub fn accepted_session(&self) -> Option<DaemonSessionId> {
        self.accepted_session
    }
}

/// Semantic colour tokens the view builders consume. Values come from the board
/// palette (warm paper, or the system palette in high contrast), so the summary
/// panel and the board share one set of colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelTokens {
    pub panel: [f32; 4],
    pub subtle: [f32; 4],
    pub primary: [f32; 4],
    pub secondary: [f32; 4],
    pub accent: [f32; 4],
    pub stroke: [f32; 4],
    pub danger: [f32; 4],
    pub warning: [f32; 4],
    pub success: [f32; 4],
    pub unknown: [f32; 4],
}

impl PanelTokens {
    pub fn from_snapshot(snapshot: &ThemeSnapshot) -> Self {
        if snapshot.high_contrast {
            return Self {
                panel: snapshot.surface_panel,
                subtle: snapshot.surface_subtle,
                primary: snapshot.text_primary,
                secondary: snapshot.text_secondary,
                accent: snapshot.accent,
                stroke: snapshot.stroke,
                danger: snapshot.danger,
                warning: snapshot.warning,
                success: snapshot.success,
                unknown: snapshot.unknown,
            };
        }
        let p = board::layout::Palette::from_theme(snapshot);
        Self {
            panel: p.base,
            subtle: p.card,
            primary: p.primary,
            secondary: p.secondary,
            accent: p.accent_ink,
            stroke: p.rule,
            danger: p.danger,
            warning: p.warning,
            success: p.success,
            unknown: p.secondary,
        }
    }

    /// Dark-mode fallback used before the first theme snapshot arrives and by
    /// layout tests; mirrors the host's dark palette.
    pub fn dark() -> Self {
        Self::from_snapshot(&ThemeSnapshot::dark())
    }
}

/// Builds presentation data solely from a read-model snapshot and viewport.
pub fn build_view(
    snapshot: Option<&ProjectSnapshot>,
    viewport: RectDip,
    tokens: &PanelTokens,
) -> PanelView {
    build_workspace_view(snapshot, viewport, None, tokens, chrono::Utc::now())
}

pub(crate) fn build_workspace_view(
    snapshot: Option<&ProjectSnapshot>,
    viewport: RectDip,
    selected_item: Option<usize>,
    tokens: &PanelTokens,
    now: chrono::DateTime<chrono::Utc>,
) -> PanelView {
    let mut nodes = Vec::new();
    let mut records = HashMap::new();
    let panel = tokens.panel;
    let subtle = tokens.subtle;
    let primary = tokens.primary;
    let secondary = tokens.secondary;
    let accent = tokens.accent;
    let mut push = |id, rect, role, text: String, action, fill, foreground| {
        nodes.push(ViewNode {
            id,
            rect,
            role,
            text,
            action,
            fill,
            foreground,
        });
    };
    push(
        1,
        viewport,
        "pane",
        String::new(),
        None,
        Some(panel),
        primary,
    );
    let Some(snapshot) = snapshot else {
        push(
            2,
            RectDip {
                x: 16.0,
                y: 16.0,
                w: (viewport.w - 32.0).max(0.0),
                h: 64.0,
            },
            "status",
            "后台连接已断开；尚无可用快照".into(),
            None,
            Some(subtle),
            primary,
        );
        push(
            3,
            RectDip {
                x: 16.0,
                y: 92.0,
                w: 120.0,
                h: 32.0,
            },
            "button",
            "重试".into(),
            Some(ACTION_REFRESH),
            Some(subtle),
            accent,
        );
        return PanelView { nodes, records };
    };
    push(
        10,
        RectDip {
            x: 16.0,
            y: 12.0,
            w: (viewport.w - 32.0).max(0.0),
            h: 32.0,
        },
        "heading",
        format!("{} · {}", snapshot.project_id, snapshot.delivery_scope_id),
        None,
        None,
        primary,
    );
    push(
        11,
        RectDip {
            x: 16.0,
            y: 48.0,
            w: (viewport.w - 32.0).max(0.0),
            h: 28.0,
        },
        "status",
        format!(
            "{} · {} · 未满足 {} · 未知 {}",
            snapshot
                .next_milestone
                .as_ref()
                .map(|item| item.name.as_str())
                .unwrap_or("—"),
            gate_status_label(snapshot.overall_gate.state),
            snapshot.overall_gate.unsatisfied_count,
            snapshot.overall_gate.unknown_count
        ),
        None,
        Some(subtle),
        primary,
    );
    let columns = if WorkspaceBreakpoint::for_width(viewport.w) == WorkspaceBreakpoint::Narrow {
        2
    } else {
        4
    };
    let metric_width =
        ((viewport.w - 32.0 - 12.0 * (columns - 1) as f32) / columns as f32).max(80.0);
    let metrics = [
        ("条件未满足", snapshot.overall_gate.unsatisfied_count),
        ("严重缺陷", snapshot.work_summary.severe_open),
        ("待验证", snapshot.work_summary.pending_verification),
        ("客户待验收", snapshot.customer_obligations.pending),
    ];
    for (index, (label, value)) in metrics.into_iter().enumerate() {
        push(
            20 + index as u64,
            RectDip {
                x: 16.0 + (index % columns) as f32 * (metric_width + 12.0),
                y: 88.0 + (index / columns) as f32 * 76.0,
                w: metric_width,
                h: 64.0,
            },
            "group",
            format!("{label}\n{value}"),
            None,
            Some(subtle),
            primary,
        );
    }
    let narrow = columns == 2;
    let status_top = if narrow { 240.0 } else { 164.0 };
    let data_freshness = freshness::assess(snapshot, now);
    push(
        30,
        RectDip {
            x: 16.0,
            y: status_top,
            w: (viewport.w - 152.0).max(0.0),
            h: 28.0,
        },
        "status",
        freshness::status_text(snapshot, &data_freshness),
        None,
        None,
        if data_freshness.healthy() {
            secondary
        } else {
            tokens.warning
        },
    );
    push(
        31,
        RectDip {
            x: (viewport.w - 120.0).max(16.0),
            y: status_top - 4.0,
            w: 104.0,
            h: 32.0,
        },
        "button",
        "刷新数据".into(),
        Some(ACTION_REFRESH),
        Some(subtle),
        accent,
    );
    let row_top = status_top + 40.0;
    let row_height = 58.0;
    let breakpoint = WorkspaceBreakpoint::for_width(viewport.w);
    if breakpoint != WorkspaceBreakpoint::Wide
        && let Some(index) = selected_item
        && let Some(item) = snapshot.preview_items.get(index)
    {
        push(
            40,
            RectDip {
                x: 16.0,
                y: row_top,
                w: 104.0,
                h: 32.0,
            },
            "button",
            "返回事项".into(),
            Some(ACTION_BACK_TO_LIST),
            Some(subtle),
            accent,
        );
        records.insert(
            41,
            RecordBinding {
                record_id: item.record_id.clone(),
                part: RecordPart::Detail,
            },
        );
        push(
            41,
            RectDip {
                x: 16.0,
                y: row_top + 44.0,
                w: (viewport.w - 32.0).max(0.0),
                h: (viewport.h - row_top - 60.0).max(80.0),
            },
            "article",
            format!(
                "{}\n{}\n负责人 {}\n下一步 {}",
                item.record_id,
                item.title,
                item.owner.as_deref().unwrap_or("—"),
                item.next_step.as_deref().unwrap_or("—")
            ),
            (!item.source_refs.is_empty()).then_some(ACTION_OPEN_BASE + index as u64),
            Some(subtle),
            primary,
        );
        return PanelView { nodes, records };
    }
    let list_width = if breakpoint == WorkspaceBreakpoint::Wide {
        (viewport.w - 408.0).max(320.0)
    } else {
        (viewport.w - 32.0).max(0.0)
    };
    let visible = ((viewport.h - row_top - 52.0).max(0.0) / row_height).floor() as usize;
    for (index, item) in snapshot.preview_items.iter().take(visible).enumerate() {
        let y = row_top + index as f32 * row_height;
        let action = Some(ACTION_SELECT_BASE + index as u64);
        records.insert(
            ROW_LOCAL_BASE + index as u64,
            RecordBinding {
                record_id: item.record_id.clone(),
                part: RecordPart::Row,
            },
        );
        push(
            ROW_LOCAL_BASE + index as u64,
            RectDip {
                x: 16.0,
                y,
                w: list_width,
                h: row_height - 6.0,
            },
            "listitem",
            format!(
                "{} · {} · {}\n{} · {}",
                item.record_id,
                item.owner.as_deref().unwrap_or("—"),
                item.due_at
                    .map(|value| value.to_rfc3339())
                    .unwrap_or_else(|| "—".into()),
                item.title,
                item.next_step.as_deref().unwrap_or("—")
            ),
            action,
            Some(subtle),
            primary,
        );
    }
    if breakpoint == WorkspaceBreakpoint::Wide {
        let detail = selected_item
            .and_then(|index| snapshot.preview_items.get(index))
            .or_else(|| snapshot.preview_items.first());
        if let Some(item) = detail {
            records.insert(
                800,
                RecordBinding {
                    record_id: item.record_id.clone(),
                    part: RecordPart::Detail,
                },
            );
        }
        push(
            800,
            RectDip {
                x: viewport.w - 376.0,
                y: row_top,
                w: 360.0,
                h: (viewport.h - row_top - 52.0).max(80.0),
            },
            "complementary",
            detail
                .map(|item| format!("事项详情\n{}\n{}", item.record_id, item.title))
                .unwrap_or_else(|| "事项详情\n暂无事项".into()),
            None,
            Some(subtle),
            primary,
        );
    }
    push(
        900,
        RectDip {
            x: (viewport.w - 152.0).max(16.0),
            y: (viewport.h - 40.0).max(row_top),
            w: 136.0,
            h: 32.0,
        },
        "button",
        "复制简报".into(),
        Some(ACTION_COPY_BRIEFING),
        Some(subtle),
        accent,
    );
    PanelView { nodes, records }
}

fn build_compact_view(
    snapshot: Option<&ProjectSnapshot>,
    viewport: RectDip,
    tokens: &PanelTokens,
) -> PanelView {
    let mut records = HashMap::new();
    let panel = tokens.panel;
    let subtle = tokens.subtle;
    let primary = tokens.primary;
    let accent = tokens.accent;
    let mut nodes = vec![ViewNode {
        id: 1,
        rect: viewport,
        role: "pane",
        text: String::new(),
        action: None,
        fill: Some(panel),
        foreground: primary,
    }];
    let inset = 12.0;
    let width = (viewport.w - inset * 2.0).max(0.0);
    let mut push = |id, rect, role, text, action, fill, foreground| {
        nodes.push(ViewNode {
            id,
            rect,
            role,
            text,
            action,
            fill,
            foreground,
        });
    };
    let Some(snapshot) = snapshot else {
        push(
            2,
            RectDip {
                x: inset,
                y: 12.0,
                w: width,
                h: 44.0,
            },
            "status",
            "后台连接已断开；尚无可用快照".into(),
            None,
            Some(subtle),
            primary,
        );
        push(
            3,
            RectDip {
                x: inset,
                y: (viewport.h - 40.0).max(60.0),
                w: 112.0,
                h: 28.0,
            },
            "button",
            "重试".into(),
            Some(ACTION_REFRESH),
            Some(subtle),
            accent,
        );
        return PanelView { nodes, records };
    };
    push(
        10,
        RectDip {
            x: inset,
            y: 8.0,
            w: width,
            h: 32.0,
        },
        "heading",
        format!("{} · {}", snapshot.project_id, snapshot.delivery_scope_id),
        None,
        None,
        primary,
    );
    push(
        11,
        RectDip {
            x: inset,
            y: 48.0,
            w: width,
            h: 44.0,
        },
        "status",
        format!(
            "门槛 {} · 未满足 {} · 未知 {}",
            gate_status_label(snapshot.overall_gate.state),
            snapshot.overall_gate.unsatisfied_count,
            snapshot.overall_gate.unknown_count
        ),
        None,
        Some(subtle),
        primary,
    );
    let items_top = 100.0;
    for (index, item) in snapshot.preview_items.iter().take(3).enumerate() {
        records.insert(
            ROW_LOCAL_BASE + index as u64,
            RecordBinding {
                record_id: item.record_id.clone(),
                part: RecordPart::Row,
            },
        );
        push(
            ROW_LOCAL_BASE + index as u64,
            RectDip {
                x: inset,
                y: items_top + index as f32 * 44.0,
                w: width,
                h: 40.0,
            },
            "listitem",
            format!("{} · {}", item.record_id, item.title),
            (!item.source_refs.is_empty()).then_some(ACTION_OPEN_BASE + index as u64),
            Some(subtle),
            primary,
        );
    }
    let footer_y = (viewport.h - 36.0).max(items_top + 132.0);
    let due = snapshot
        .next_milestone
        .as_ref()
        .map(|milestone| {
            milestone
                .due_at
                .map(|date| date.to_rfc3339())
                .unwrap_or_else(|| "日期未知".into())
        })
        .unwrap_or_else(|| "无里程碑".into());
    push(
        20,
        RectDip {
            x: inset,
            y: footer_y,
            w: (width - 112.0).max(80.0),
            h: 28.0,
        },
        "status",
        format!("下一里程碑 {due}"),
        None,
        None,
        primary,
    );
    push(
        21,
        RectDip {
            x: (viewport.w - 108.0).max(inset),
            y: footer_y,
            w: 96.0,
            h: 28.0,
        },
        "button",
        "展开".into(),
        Some(ACTION_EXPAND),
        Some(subtle),
        accent,
    );
    PanelView { nodes, records }
}

pub(crate) fn build_capsule_view(
    snapshot: Option<&ProjectSnapshot>,
    viewport: RectDip,
    tokens: &PanelTokens,
    now: chrono::DateTime<chrono::Utc>,
) -> PanelView {
    let panel = tokens.panel;
    let badge = tokens.subtle;
    let primary = tokens.primary;
    let accent = tokens.accent;
    let height = viewport.h.max(48.0);
    let project_width = if viewport.w < 360.0 { 88.0 } else { 112.0 };
    let status_width = if viewport.w < 360.0 { 88.0 } else { 112.0 };
    let (project, status, pending) = snapshot
        .map(|snapshot| {
            let unknown = snapshot.overall_gate.unknown_count;
            let unsatisfied = snapshot.overall_gate.unsatisfied_count;
            let label = if unknown > 0 {
                format!("未知 {unknown}")
            } else if unsatisfied > 0 {
                format!("未满足 {unsatisfied}")
            } else {
                gate_status_label(snapshot.overall_gate.state).into()
            };
            (
                snapshot.project_id.to_string(),
                label,
                unknown + unsatisfied,
            )
        })
        .unwrap_or_else(|| ("SPM".into(), "未知".into(), 0));
    // A stale or degraded capsule keeps its gate counts but is marked and tinted.
    let attention = snapshot.is_some_and(|s| !freshness::assess(s, now).healthy());
    let mut nodes = vec![ViewNode {
        id: 1,
        rect: viewport,
        role: "toolbar",
        text: String::new(),
        action: None,
        fill: Some(panel),
        foreground: primary,
    }];
    nodes.push(ViewNode {
        id: 10,
        rect: RectDip {
            x: 8.0,
            y: (height - 32.0) / 2.0,
            w: 32.0,
            h: 32.0,
        },
        role: "grip",
        text: "⋮⋮".into(),
        action: None,
        fill: None,
        foreground: primary,
    });
    nodes.push(ViewNode {
        id: 11,
        rect: RectDip {
            x: 44.0,
            y: (height - 32.0) / 2.0,
            w: project_width,
            h: 32.0,
        },
        role: "heading",
        text: project,
        action: None,
        fill: None,
        foreground: primary,
    });
    nodes.push(ViewNode {
        id: 12,
        rect: RectDip {
            x: 48.0 + project_width,
            y: (height - 32.0) / 2.0,
            w: status_width,
            h: 32.0,
        },
        role: "status",
        text: if attention {
            format!("⚠ {status} · {pending}")
        } else {
            format!("{status} · {pending}")
        },
        action: None,
        fill: Some(badge),
        foreground: if attention { tokens.warning } else { primary },
    });
    nodes.push(ViewNode {
        id: 13,
        rect: RectDip {
            x: (viewport.w - 44.0).max(232.0),
            y: (height - 32.0) / 2.0,
            w: 32.0,
            h: 32.0,
        },
        role: "button",
        text: "↗".into(),
        action: Some(ACTION_EXPAND),
        fill: Some(badge),
        foreground: accent,
    });
    PanelView {
        nodes,
        records: HashMap::new(),
    }
}

pub fn build_presentation_view(
    snapshot: Option<&ProjectSnapshot>,
    presentation: Presentation,
    viewport: RectDip,
    tokens: &PanelTokens,
) -> PanelView {
    build_presentation_view_with_selection(
        snapshot,
        presentation,
        viewport,
        None,
        tokens,
        chrono::Utc::now(),
    )
}

pub(crate) fn build_presentation_view_with_selection(
    snapshot: Option<&ProjectSnapshot>,
    presentation: Presentation,
    viewport: RectDip,
    selected_item: Option<usize>,
    tokens: &PanelTokens,
    now: chrono::DateTime<chrono::Utc>,
) -> PanelView {
    match presentation {
        Presentation::Workspace => {
            build_workspace_view(snapshot, viewport, selected_item, tokens, now)
        }
        Presentation::Compact => build_compact_view(snapshot, viewport, tokens),
        Presentation::Capsule => build_capsule_view(snapshot, viewport, tokens, now),
    }
}

pub(crate) fn gate_status_label(status: GateStatus) -> &'static str {
    match status {
        GateStatus::Satisfied => "已满足",
        GateStatus::Unsatisfied => "未满足",
        GateStatus::Unknown => "未知",
        GateStatus::NotApplicable => "未完成",
    }
}

pub fn layout_snapshot(view: &PanelView, revision: u64) -> LayoutSnapshot {
    LayoutSnapshot {
        revision,
        hits: view
            .nodes
            .iter()
            .filter_map(|node| {
                node.action.map(|action| HitNode {
                    id: node.id,
                    rect: node.rect,
                    action,
                })
            })
            .collect(),
        semantics: view
            .nodes
            .iter()
            .map(|node| SemanticNode {
                id: node.id,
                parent: (node.id != 1).then_some(1),
                role: node.role.into(),
                name: node.text.clone(),
                rect: node.rect,
                action: node.action,
            })
            .collect(),
    }
}

pub fn hit_test(layout: &LayoutSnapshot, x: f32, y: f32) -> Option<u64> {
    layout
        .hits
        .iter()
        .rev()
        .find(|node| node.rect.contains(x, y))
        .map(|node| node.action)
}

/// Presentation adapter: business view nodes become a validated immutable scene.
/// Role-to-style mapping happens once during preparation, never during paint.
pub(crate) fn prepare_scene(
    view: PanelView,
    identity: FrameIdentity,
    viewport: RectDip,
    text_scale: f32,
) -> Result<Scene> {
    let in_toolbar = view
        .nodes
        .first()
        .is_some_and(|node| node.role == "toolbar");
    let nodes = view
        .nodes
        .into_iter()
        .map(|node| {
            let fill = if node.role == "pane" { None } else { node.fill };
            let align = text_align(node.role, in_toolbar);
            let text_inset = match align {
                TextAlign::Center => [0.0, 0.0],
                TextAlign::MiddleLeading => [6.0 * text_scale, 0.0],
                TextAlign::TopLeading => [6.0 * text_scale, 4.0 * text_scale],
            };
            SceneNode {
                id: node.id,
                parent: (node.id != 1).then_some(1),
                rect: node.rect,
                name: node.text.clone(),
                text: node.text,
                role: node.role.into(),
                action: node.action,
                style: NodeStyle {
                    stroke: None,
                    size: if node.role == "heading" {
                        design::TITLE
                    } else {
                        design::BODY
                    } * text_scale,
                    weight: if node.role == "heading" || node.action.is_some() {
                        600
                    } else {
                        400
                    },
                    font: FontRole::Text,
                    foreground: node.foreground,
                    fill,
                    radius: if node.role == "toolbar" {
                        node.rect.h / 2.0
                    } else {
                        design::CONTROL_RADIUS * text_scale
                    },
                    text_inset,
                    align,
                    path: None,
                },
            }
        })
        .collect();
    Scene::new(identity, viewport, nodes)
}

/// Buttons and capsule pills centre their label; single-line rows and labels
/// centre vertically; wrapped body text keeps the top-leading origin.
fn text_align(role: &str, in_toolbar: bool) -> TextAlign {
    match role {
        "button" | "grip" => TextAlign::Center,
        "status" if in_toolbar => TextAlign::Center,
        "heading" | "status" | "listitem" => TextAlign::MiddleLeading,
        _ => TextAlign::TopLeading,
    }
}

//! Scene layout and pagination for the TODO widget.

use super::*;
use crate::NARROW_WIDTH;

pub(super) const LIST_TOP: f32 = 78.0;
pub(super) const ROW_HEIGHT: f32 = 40.0;
pub(super) const ROW_PITCH: f32 = 44.0;
const FOOTER_HEIGHT: f32 = 28.0;
const FOOTER_BOTTOM: f32 = 12.0;

pub(super) fn footer_y(height: f32) -> f32 {
    height - FOOTER_BOTTOM - FOOTER_HEIGHT
}

pub(super) fn page_capacity(height: f32) -> usize {
    let list = footer_y(height) - 6.0 - LIST_TOP;
    ((list + ROW_PITCH - ROW_HEIGHT) / ROW_PITCH)
        .floor()
        .max(1.0) as usize
}

/// Display order: pending tasks keep their order, completed ones sink below them.
/// Actions still address the stored index, so reordering never changes commands.
pub(super) fn display_order(config: &TodoConfig) -> Vec<(usize, &TodoTask)> {
    let mut order: Vec<_> = config.tasks.iter().enumerate().collect();
    order.sort_by_key(|(_, task)| task.done);
    order
}

pub(super) fn build_todo(
    frame: &mut WidgetFrame,
    config: &TodoConfig,
    page: usize,
    capacity: usize,
    can_undo: bool,
    colors: Colors,
    chinese: bool,
    motion: Option<(&ListMotion, f32)>,
) {
    frame.ground(colors);
    let total = config.tasks.len();
    let done = config.tasks.iter().filter(|task| task.done).count();
    let pending = total - done;
    let full = total >= MAX_TASKS;
    if frame.viewport.h < CAPSULE_HEIGHT {
        // The capsule names the next open task; clicking it adds a new one.
        let next = config.tasks.iter().find(|task| !task.done);
        let summary = match (next, chinese) {
            (Some(task), true) => format!("待办 {pending} · {}", task.title),
            (Some(task), false) => format!("{pending} to do · {}", task.title),
            (None, true) if total > 0 => "待办已全部完成".to_string(),
            (None, false) if total > 0 => "All tasks done".to_string(),
            (None, true) => "暂无任务".to_string(),
            (None, false) => "Nothing to do".to_string(),
        };
        build_capsule(
            frame,
            summary,
            (!full).then_some(ADD),
            Some(colors.subtle),
            colors,
        );
        return;
    }
    // Narrow panels (small fences or large text scales) collapse labels to icons.
    let narrow = frame.viewport.w < NARROW_WIDTH;
    let meta = match (chinese, total, pending) {
        (true, 0, _) => "没有任务".to_string(),
        (false, 0, _) => "No tasks".to_string(),
        (true, _, 0) => format!("{total} 项已全部完成"),
        (false, _, 0) => format!("All {total} done"),
        (true, _, _) => format!("{pending} 项待办 · {done} 项已完成"),
        (false, _, _) => format!("{pending} to do · {done} done"),
    };
    build_panel_header(
        frame,
        if chinese { "待办" } else { "To do" },
        meta,
        &[HeaderAction {
            id: 2,
            content: match (full, chinese, narrow) {
                (true, true, _) => Control::Text("已满"),
                (true, false, _) => Control::Text("Full"),
                (false, true, true) => Control::Icon(glyph::ADD, "添加"),
                (false, false, true) => Control::Icon(glyph::ADD, "Add"),
                (false, true, false) => Control::Text("+ 添加"),
                (false, false, false) => Control::Text("+ Add"),
            },
            kind: design::ButtonKind::Accent,
            action: (!full).then_some(ADD),
            width: if narrow && !full {
                design::CONTROL_HEIGHT
            } else {
                76.0
            },
        }],
        colors,
    );
    let v = frame.viewport;
    let width = (v.w - design::CONTENT_INSET * 2.0).max(0.0);
    let left = v.x + design::CONTENT_INSET;
    if total > 0 {
        let track = RectDip {
            x: left,
            y: v.y + CONTENT_TOP,
            w: width,
            h: 4.0,
        };
        frame.add(
            WidgetElement::text(10, track, "", design::CAPTION, 400, colors.secondary)
                .role("progressbar")
                .fill(Some(colors.subtle), 2.0),
        );
        frame.set_last_accessible_name(if chinese {
            format!("已完成 {done}/{total}")
        } else {
            format!("{done} of {total} done")
        });
        let ratio = done as f32 / total as f32;
        let ratio = motion.map_or(ratio, |(m, t)| lerp(m.from_ratio, ratio, t));
        if ratio > 0.0 {
            frame.add(
                WidgetElement::text(
                    11,
                    RectDip {
                        w: track.w * ratio,
                        ..track
                    },
                    "",
                    design::CAPTION,
                    400,
                    colors.accent,
                )
                .parent(10)
                .role("presentation")
                .fill(Some(colors.accent), 2.0),
            );
        }
    } else {
        let list_bottom = v.y + footer_y(v.h) - 6.0;
        let middle = (v.y + LIST_TOP + list_bottom) / 2.0;
        frame.add(
            WidgetElement::text(
                12,
                RectDip {
                    x: left,
                    y: middle - 52.0,
                    w: width,
                    h: 36.0,
                },
                glyph::CHECKLIST,
                28.0,
                400,
                colors.faint(),
            )
            .role("presentation")
            .icon()
            .align(TextAlign::Center),
        );
        frame.set_last_accessible_name(String::new());
        frame.add(
            WidgetElement::text(
                9,
                RectDip {
                    x: left,
                    y: middle - 12.0,
                    w: width,
                    h: 24.0,
                },
                if chinese {
                    "暂无任务"
                } else {
                    "Nothing to do"
                },
                design::SUBTITLE,
                600,
                colors.secondary,
            )
            .align(TextAlign::Center),
        );
        frame.add(
            WidgetElement::text(
                13,
                RectDip {
                    x: left,
                    y: middle + 14.0,
                    w: width,
                    h: 20.0,
                },
                if chinese {
                    "点击“添加”创建第一项"
                } else {
                    "Use Add to create your first task"
                },
                design::CAPTION,
                400,
                colors.secondary,
            )
            .align(TextAlign::Center),
        );
    }
    let start = page.saturating_mul(capacity);
    for (slot, (index, task)) in display_order(config)
        .into_iter()
        .skip(start)
        .take(capacity)
        .enumerate()
    {
        // FLIP: rows start from their previous slot and glide to the new one;
        // a new row rises 8 DIP while fading in.
        let to = slot as f32;
        let (from, opacity, rise) = match motion {
            Some((m, t)) if m.emphasis == Emphasis::Added(task.id) => (to, t, 8.0 * (1.0 - t)),
            Some((m, t)) => {
                let from = m
                    .from_slots
                    .get(&task.id)
                    .map(|from| from - start as f32)
                    .filter(|from| (-1.0..=capacity as f32).contains(from));
                match from {
                    Some(from) => (lerp(from, to, t), 1.0, 0.0),
                    None => (to, t, 0.0),
                }
            }
            None => (to, 1.0, 0.0),
        };
        let row = RectDip {
            x: left,
            y: v.y + LIST_TOP + from * ROW_PITCH + rise,
            w: width,
            h: ROW_HEIGHT,
        };
        let ink = fade(
            if task.done {
                colors.secondary
            } else {
                colors.primary
            },
            opacity,
        );
        // Completed rows drop their card so pending work stays visually dominant;
        // a toggled row's card fades rather than vanishing.
        let toggle = motion
            .filter(|(m, _)| m.emphasis == Emphasis::Toggled(task.id))
            .map(|(_, t)| t);
        let card = match (task.done, toggle) {
            (true, Some(t)) => 1.0 - t,
            (true, None) => 0.0,
            (false, Some(t)) => t,
            (false, None) => 1.0,
        } * opacity;
        frame.add(
            WidgetElement::text(task_node(task.id, 0), row, "", design::BODY, 400, ink)
                .role("group")
                .fill(
                    (card > 0.0).then(|| fade(colors.subtle, card)),
                    design::CARD_RADIUS,
                ),
        );
        frame.add(
            WidgetElement::text(
                task_node(task.id, 1),
                RectDip { w: 40.0, ..row },
                if task.done {
                    glyph::CHECKBOX_CHECKED
                } else {
                    glyph::CHECKBOX
                },
                // The checkbox pops a quarter larger at the middle of its toggle.
                18.0 * (1.0 + 0.25 * (std::f32::consts::PI * toggle.unwrap_or(1.0)).sin()),
                400,
                if task.done {
                    fade(colors.accent_ink, opacity)
                } else {
                    ink
                },
            )
            .parent(task_node(task.id, 0))
            .role("checkbox")
            .action(Some(TASK_BASE + index as u64))
            .icon()
            .align(TextAlign::Center),
        );
        frame.set_last_accessible_name(if chinese {
            format!(
                "{}：{}",
                if task.done {
                    "已完成，点击恢复"
                } else {
                    "未完成，点击完成"
                },
                task.title
            )
        } else {
            format!(
                "{}: {}",
                if task.done {
                    "Completed, mark pending"
                } else {
                    "Pending, mark complete"
                },
                task.title
            )
        });
        // Keep the complete title in the text/semantic node. The renderer clips
        // to this rectangle; opening the editor reveals the complete text.
        frame.add(
            WidgetElement::text(
                task_node(task.id, 2),
                RectDip {
                    x: row.x + 40.0,
                    w: (row.w - 48.0).max(0.0),
                    ..row
                },
                &task.title,
                design::BODY,
                400,
                ink,
            )
            .parent(task_node(task.id, 0))
            .role("button")
            .action(Some(EDIT_BASE + index as u64))
            .align(TextAlign::MiddleLeading),
        );
    }
    let footer = RectDip {
        x: left,
        y: v.y + footer_y(v.h),
        w: 0.0,
        h: FOOTER_HEIGHT,
    };
    let mut x = left;
    if done > 0 {
        let label = match (chinese, narrow) {
            (true, false) => format!("清除已完成 · {done}"),
            (false, false) => format!("Clear done · {done}"),
            (true, true) => format!("清除 {done} 项已完成"),
            (false, true) => format!("Clear {done} done"),
        };
        let w = if narrow { FOOTER_HEIGHT } else { 128.0 };
        frame.button(
            4,
            RectDip { x, w, ..footer },
            if narrow {
                Control::Icon(glyph::BROOM, &label)
            } else {
                Control::Text(&label)
            },
            design::ButtonKind::Subtle,
            Some(CLEAR_DONE),
            colors,
        );
        x += w + 6.0;
    }
    if can_undo {
        frame.button(
            5,
            RectDip {
                x,
                w: FOOTER_HEIGHT,
                ..footer
            },
            Control::Icon(
                glyph::UNDO,
                if chinese {
                    "撤销上一步"
                } else {
                    "Undo last"
                },
            ),
            design::ButtonKind::Flat,
            Some(UNDO),
            colors,
        );
        x += FOOTER_HEIGHT + 6.0;
    }
    let pages = total.max(1).div_ceil(capacity);
    if pages > 1 {
        let right = left + width;
        let label_w = (right - x - FOOTER_HEIGHT * 2.0).clamp(0.0, 48.0);
        let label_w = if label_w < 24.0 { 0.0 } else { label_w };
        frame.button(
            6,
            RectDip {
                x: right - FOOTER_HEIGHT * 2.0 - label_w,
                w: FOOTER_HEIGHT,
                ..footer
            },
            Control::Icon(
                glyph::CHEVRON_LEFT,
                if chinese {
                    "上一页"
                } else {
                    "Previous page"
                },
            ),
            design::ButtonKind::Flat,
            (page > 0).then_some(PREVIOUS_PAGE),
            colors,
        );
        if label_w > 0.0 {
            frame.add(
                WidgetElement::text(
                    7,
                    RectDip {
                        x: right - FOOTER_HEIGHT - label_w,
                        w: label_w,
                        ..footer
                    },
                    format!("{}/{}", page + 1, pages),
                    design::CAPTION,
                    400,
                    colors.secondary,
                )
                .align(TextAlign::Center),
            );
        }
        frame.button(
            8,
            RectDip {
                x: right - FOOTER_HEIGHT,
                w: FOOTER_HEIGHT,
                ..footer
            },
            Control::Icon(
                glyph::CHEVRON_RIGHT,
                if chinese { "下一页" } else { "Next page" },
            ),
            design::ButtonKind::Flat,
            (page + 1 < pages).then_some(NEXT_PAGE),
            colors,
        );
    }
}

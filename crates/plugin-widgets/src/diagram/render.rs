//! Scene rendering for flowcharts, Gantt charts, and diagnostic banners.

use super::*;
use pecofence_plugin_api::paper::mix;

pub(super) struct View<'a> {
    pub(super) empty: bool,
    pub(super) rendered: Option<&'a Rendered>,
    pub(super) error: Option<&'a Diagnostic>,
    pub(super) can_undo: bool,
    /// Entrance progress after an edit, 0..=1.
    pub(super) appear: f32,
    pub(super) today: NaiveDate,
}

fn short_date(date: NaiveDate, chinese: bool) -> String {
    if chinese {
        format!("{}月{}日", date.month(), date.day())
    } else {
        date.format("%b %-d").to_string()
    }
}

fn summary(diagram: &Diagram, chinese: bool) -> String {
    match (diagram, chinese) {
        (Diagram::Flowchart(chart), true) => format!("流程图 · {} 个节点", chart.nodes.len()),
        (Diagram::Flowchart(chart), false) => format!("Flowchart · {} nodes", chart.nodes.len()),
        (Diagram::Gantt(chart), _) => {
            let kind = if chinese { "甘特图" } else { "Gantt" };
            match chart.span() {
                Some((start, end)) => format!(
                    "{kind} · {} – {}",
                    short_date(start, chinese),
                    short_date(end.pred_opt().unwrap_or(end), chinese)
                ),
                None if chinese => format!("{kind} · 暂无任务"),
                None => format!("{kind} · no tasks"),
            }
        }
    }
}

pub(super) fn build_diagram(frame: &mut WidgetFrame, view: &View, colors: Colors, chinese: bool) {
    frame.ground(colors);
    let diagram = view.rendered.map(|r| &r.diagram);
    if frame.viewport.h < CAPSULE_HEIGHT {
        let text = match (view.error, diagram) {
            (Some(_), _) if chinese => "图表源码有误".to_string(),
            (Some(_), _) => "Diagram source has an error".to_string(),
            (None, Some(diagram)) => match diagram.title() {
                Some(title) => format!("{title} · {}", summary(diagram, chinese)),
                None => summary(diagram, chinese),
            },
            (None, None) if chinese => "空白图表".to_string(),
            (None, None) => "Empty diagram".to_string(),
        };
        build_capsule(frame, text, Some(EDIT), Some(colors.subtle), colors);
        return;
    }
    let narrow = frame.viewport.w < 300.0;
    let mut actions = Vec::new();
    if view.can_undo {
        actions.push(HeaderAction {
            id: 6,
            content: Control::Icon(
                glyph::UNDO,
                if chinese {
                    "撤销上一步"
                } else {
                    "Undo last"
                },
            ),
            kind: design::ButtonKind::Flat,
            action: Some(UNDO),
            width: design::CONTROL_HEIGHT,
        });
    }
    actions.push(HeaderAction {
        id: 2,
        content: if narrow {
            Control::Icon(
                glyph::EDIT,
                if chinese {
                    "编辑源码"
                } else {
                    "Edit source"
                },
            )
        } else {
            Control::Text(if chinese { "编辑" } else { "Edit" })
        },
        kind: design::ButtonKind::Accent,
        action: Some(EDIT),
        width: if narrow { design::CONTROL_HEIGHT } else { 64.0 },
    });
    let title = diagram
        .and_then(Diagram::title)
        .map(str::to_string)
        .unwrap_or_else(|| if chinese { "图表" } else { "Diagram" }.to_string());
    let meta = match (view.error, diagram, view.empty) {
        (Some(_), Some(_), _) if chinese => "源码有误 · 显示上次成功的图".to_string(),
        (Some(_), Some(_), _) => "Source error · showing the last good diagram".to_string(),
        (Some(_), None, _) if chinese => "源码有误".to_string(),
        (Some(_), None, _) => "Source error".to_string(),
        (None, Some(diagram), _) => summary(diagram, chinese),
        (None, None, _) if chinese => "空白图表".to_string(),
        (None, None, _) => "Empty diagram".to_string(),
    };
    build_panel_header(frame, title, meta, &actions, colors);
    if view.error.is_some()
        && !colors.high_contrast
        && let Some(node) = frame.nodes.iter_mut().find(|n| n.id == HEADER_META)
    {
        node.style.foreground = colors.paper_ink(paper::WARNING_INK);
    }
    let v = frame.viewport;
    let stage = stage_rect(v);
    let stage_fill = if colors.high_contrast {
        colors.subtle
    } else {
        colors.tone_surface(paper::STAGE)
    };
    frame.add(
        WidgetElement::text(STAGE, stage, "", design::BODY, 400, colors.primary)
            .role("button")
            .fill(Some(stage_fill), design::CARD_RADIUS)
            .action(Some(EDIT)),
    );
    frame.set_last_accessible_name(
        if chinese {
            "编辑图表源码"
        } else {
            "Edit diagram source"
        }
        .into(),
    );
    let ink = Ink::new(
        colors,
        if view.error.is_some() {
            0.4
        } else {
            view.appear
        },
    );
    let mut area = RectDip {
        x: stage.x + 12.0,
        y: stage.y + 12.0,
        w: (stage.w - 24.0).max(0.0),
        h: (stage.h - 24.0).max(0.0),
    };
    // Warnings take a banner below the drawing rather than covering it.
    let warnings: Vec<&Diagnostic> = view
        .rendered
        .filter(|_| view.error.is_none())
        .map(|r| {
            r.warnings
                .iter()
                .filter(|w| w.severity == Severity::Warning)
                .collect()
        })
        .unwrap_or_default();
    let warning_banner = warnings.first().map(|first| {
        let h = banner_height(first).min(area.h);
        area.h = (area.h - h - 8.0).max(0.0);
        RectDip {
            y: area.y + area.h + 8.0,
            h,
            ..area
        }
    });
    match view.rendered {
        Some(Rendered {
            diagram: Diagram::Flowchart(chart),
            flow: Some(layout),
            ..
        }) => draw_flowchart(frame, chart, layout, area, ink, chinese),
        Some(Rendered {
            diagram: Diagram::Gantt(chart),
            names_width,
            ..
        }) => draw_gantt(frame, chart, *names_width, area, ink, view.today, chinese),
        _ if view.error.is_none() => {
            let middle = area.y + area.h / 2.0;
            frame.add(
                WidgetElement::text(
                    EMPTY_TITLE,
                    RectDip {
                        y: middle - 24.0,
                        h: 24.0,
                        ..area
                    },
                    if chinese {
                        "用 Mermaid 写一张图"
                    } else {
                        "Draw a diagram with Mermaid"
                    },
                    design::SUBTITLE,
                    600,
                    colors.secondary,
                )
                .parent(STAGE)
                .align(TextAlign::Center),
            );
            frame.add(
                WidgetElement::text(
                    EMPTY_HINT,
                    RectDip {
                        y: middle + 4.0,
                        h: 20.0,
                        ..area
                    },
                    if chinese {
                        "点击编辑 · 支持 flowchart 与 gantt"
                    } else {
                        "Click to edit · flowchart and gantt"
                    },
                    design::CAPTION,
                    400,
                    colors.secondary,
                )
                .parent(STAGE)
                .align(TextAlign::Center),
            );
        }
        _ => {}
    }
    if let Some(error) = view.error {
        let h = banner_height(error).min(area.h);
        let y = if view.rendered.is_some() {
            area.y + area.h - h
        } else {
            area.y + (area.h - h) / 2.0
        };
        draw_banner(frame, error, 0, RectDip { y, h, ..area }, colors, chinese);
    } else if let (Some(banner), Some(first)) = (warning_banner, warnings.first()) {
        draw_banner(frame, first, warnings.len() - 1, banner, colors, chinese);
    }
}

/// Colors for diagram parts, faded together for the entrance and the error state.
#[derive(Clone, Copy)]
struct Ink {
    colors: Colors,
    opacity: f32,
}

impl Ink {
    fn new(colors: Colors, opacity: f32) -> Self {
        Self {
            colors,
            opacity: opacity.clamp(0.0, 1.0),
        }
    }
    fn surface(&self, paper: [f32; 4]) -> [f32; 4] {
        let fill = if self.colors.high_contrast {
            self.colors.subtle
        } else if paper == paper::TERRACOTTA {
            self.colors.accent
        } else {
            self.colors.tone_surface(paper)
        };
        fade(fill, self.opacity)
    }
    fn line(&self, paper: [f32; 4], system: [f32; 4]) -> [f32; 4] {
        fade(
            if self.colors.high_contrast {
                system
            } else {
                self.colors.paper_ink(paper)
            },
            self.opacity,
        )
    }
    fn text(&self) -> [f32; 4] {
        fade(self.colors.primary, self.opacity)
    }
    fn secondary(&self) -> [f32; 4] {
        fade(self.colors.secondary, self.opacity)
    }
}

/// Rounded-rectangle outline as a closed polyline (four points per corner).
fn rounded_outline(b: RectDip, radius: f32) -> Vec<(f32, f32)> {
    let r = radius.min(b.w / 2.0).min(b.h / 2.0).max(0.0);
    let corners = [
        (b.x + b.w - r, b.y + r, -90.0f32),
        (b.x + b.w - r, b.y + b.h - r, 0.0),
        (b.x + r, b.y + b.h - r, 90.0),
        (b.x + r, b.y + r, 180.0),
    ];
    let mut points = Vec::with_capacity(20);
    for (cx, cy, start) in corners {
        for step in 0..=4 {
            let angle = (start + step as f32 * 22.5).to_radians();
            points.push((cx + r * angle.cos(), cy + r * angle.sin()));
        }
    }
    points
}

fn bounds(points: &[(f32, f32)]) -> RectDip {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    RectDip {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

fn arrow_head(tip: (f32, f32), from: (f32, f32), size: f32) -> Vec<(f32, f32)> {
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
    let (ux, uy) = (dx / len, dy / len);
    let back = (tip.0 - ux * size, tip.1 - uy * size);
    let half = size * 0.55;
    vec![
        (back.0 - uy * half, back.1 + ux * half),
        tip,
        (back.0 + uy * half, back.1 - ux * half),
    ]
}

fn draw_flowchart(
    frame: &mut WidgetFrame,
    chart: &Flowchart,
    layout: &FlowLayout,
    area: RectDip,
    ink: Ink,
    chinese: bool,
) {
    if chart.nodes.is_empty() || area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    // Fit to the stage, never enlarging and never below MIN_SCALE. Text and geometry
    // use the same scale, so every label keeps the proportion of its reserved box.
    let scale = (area.w / layout.width.max(1.0))
        .min(area.h / layout.height.max(1.0))
        .clamp(MIN_SCALE, 1.0);
    let clipped = layout.width * scale > area.w + 0.5 || layout.height * scale > area.h + 0.5;
    let clip = Clip(area);
    let ox = area.x + ((area.w - layout.width * scale) / 2.0).max(0.0);
    let oy = area.y + ((area.h - layout.height * scale) / 2.0).max(0.0);
    let map = |(x, y): (f32, f32)| (ox + x * scale, oy + y * scale);
    let colors = ink.colors;
    let rect = |b: mermaid::Box2| {
        let (x, y) = map((b.x, b.y));
        RectDip {
            x,
            y,
            w: b.w * scale,
            h: b.h * scale,
        }
    };
    // Subgraph borders, parents first so nested ones paint on top.
    for (k, (cluster, border)) in chart.clusters.iter().zip(&layout.clusters).enumerate() {
        let Some(border) = border else { continue };
        let r = rect(*border);
        let Some(visible) = clip.rect(r) else {
            continue;
        };
        let id = k as u64;
        frame.add(
            WidgetElement::text(CLUSTER | id, visible, "", design::CAPTION, 400, ink.text())
                .parent(STAGE)
                .role("group")
                .fill(Some(ink.surface(paper::CARD)), 8.0 * scale),
        );
        frame.set_last_accessible_name(cluster.title.clone());
        clip.stroke(
            frame,
            CLUSTER_OUTLINE | id,
            rounded_outline(r, 8.0 * scale),
            true,
            ink.line(paper::SHAPE_LINE, colors.secondary),
            1.0,
        );
        let title = RectDip {
            x: r.x + 8.0 * scale,
            y: r.y + 2.0 * scale,
            w: (r.w - 16.0 * scale).max(0.0),
            h: mermaid::CLUSTER_TITLE * scale,
        };
        if clip.holds(title) {
            frame.add(
                WidgetElement::text(
                    CLUSTER_TITLE | id,
                    title,
                    &cluster.title,
                    design::CAPTION * scale,
                    600,
                    ink.secondary(),
                )
                .parent(STAGE)
                .align(TextAlign::MiddleLeading),
            );
        }
    }
    let link = ink.line(paper::LINK, colors.secondary);
    for (i, edge) in layout.edges.iter().enumerate() {
        let points: Vec<(f32, f32)> = edge.points.iter().copied().map(map).collect();
        let (rgba, width) = match edge.stroke {
            Stroke::Solid => (link, 1.5),
            Stroke::Thick => (ink.text(), 2.5),
            Stroke::Dotted => (fade(link, 0.6), 1.0),
        };
        clip.stroke(frame, EDGE | i as u64, points.clone(), false, rgba, width);
        if edge.arrow && points.len() >= 2 {
            let tip = points[points.len() - 1];
            let head = arrow_head(tip, points[points.len() - 2], 7.0 * scale);
            clip.stroke(frame, ARROW | i as u64, head, true, rgba, width);
        }
        if let Some((text, b)) = &edge.label
            && clip.holds(rect(*b))
        {
            let r = rect(*b);
            frame.add(
                WidgetElement::text(
                    EDGE_LABEL | i as u64,
                    r,
                    text,
                    mermaid::EDGE_LABEL_SIZE * scale,
                    400,
                    ink.secondary(),
                )
                .parent(STAGE)
                .fill(Some(ink.surface(paper::STAGE)), r.h.min(r.w) / 2.0)
                .align(TextAlign::Center),
            );
        }
    }
    for (i, node) in chart.nodes.iter().enumerate() {
        let rect = rect(layout.boxes[i]);
        let Some(visible) = clip.rect(rect) else {
            continue;
        };
        // A node cut by the stage edge keeps its outline and name but not its text.
        let whole = visible == rect;
        let radius = match node.shape {
            Shape::Rect => 6.0,
            Shape::Round => 12.0,
            Shape::Stadium | Shape::Circle => rect.h / 2.0,
            Shape::Diamond => 0.0,
        } * if node.shape == Shape::Circle || node.shape == Shape::Stadium {
            1.0
        } else {
            scale
        };
        let outline = if node.shape == Shape::Diamond {
            vec![
                (rect.x + rect.w / 2.0, rect.y),
                (rect.x + rect.w, rect.y + rect.h / 2.0),
                (rect.x + rect.w / 2.0, rect.y + rect.h),
                (rect.x, rect.y + rect.h / 2.0),
            ]
        } else {
            rounded_outline(rect, radius)
        };
        let fill = (node.shape != Shape::Diamond).then(|| ink.surface(paper::SHAPE));
        let label = &layout.labels[i];
        frame.add(
            WidgetElement::text(
                NODE | i as u64,
                visible,
                if whole { label.as_str() } else { "" },
                mermaid::LABEL_SIZE * scale,
                400,
                ink.text(),
            )
            .parent(STAGE)
            .fill(fill, radius)
            .align(TextAlign::Center),
        );
        frame.set_last_accessible_name(label.clone());
        clip.stroke(
            frame,
            NODE_OUTLINE | i as u64,
            outline,
            true,
            ink.line(paper::SHAPE_LINE, colors.primary),
            1.0,
        );
    }
    if clipped {
        let text = if chinese {
            format!("图表过大 · 按 {:.0}% 显示，其余已裁剪", scale * 100.0)
        } else {
            format!(
                "Too large to fit · shown at {:.0}%, the rest is clipped",
                scale * 100.0
            )
        };
        let w = (Estimate.line_width(&text, design::CAPTION) + 20.0).min(area.w);
        frame.add(
            WidgetElement::text(
                CLIPPED,
                RectDip {
                    x: area.x + area.w - w,
                    y: area.y + area.h - 24.0,
                    w,
                    h: 24.0,
                },
                text,
                design::CAPTION,
                600,
                colors.paper_ink(paper::WARNING_INK),
            )
            .parent(STAGE)
            .role("status")
            .fill(Some(colors.tone_surface(paper::WARNING_WASH)), 12.0)
            .align(TextAlign::Center),
        );
    }
}

/// The visible drawing area: shapes inside it draw whole, the rest is cut at its edge.
#[derive(Clone, Copy)]
struct Clip(RectDip);

impl Clip {
    fn holds(&self, r: RectDip) -> bool {
        let a = self.0;
        r.x >= a.x - 0.5
            && r.y >= a.y - 0.5
            && r.x + r.w <= a.x + a.w + 0.5
            && r.y + r.h <= a.y + a.h + 0.5
    }

    /// The part of `r` inside the area, `r` itself when it fits.
    fn rect(&self, r: RectDip) -> Option<RectDip> {
        if self.holds(r) {
            return Some(r);
        }
        let a = self.0;
        let (x, y) = (r.x.max(a.x), r.y.max(a.y));
        let (x1, y1) = ((r.x + r.w).min(a.x + a.w), (r.y + r.h).min(a.y + a.h));
        (x1 > x && y1 > y).then_some(RectDip {
            x,
            y,
            w: x1 - x,
            h: y1 - y,
        })
    }

    /// Liang–Barsky: the part of segment `p`–`q` inside the area.
    fn segment(&self, p: (f32, f32), q: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
        let a = self.0;
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (step, room) in [
            (-dx, p.0 - a.x),
            (dx, a.x + a.w - p.0),
            (-dy, p.1 - a.y),
            (dy, a.y + a.h - p.1),
        ] {
            if step == 0.0 {
                if room < 0.0 {
                    return None;
                }
            } else if step < 0.0 {
                t0 = t0.max(room / step);
            } else {
                t1 = t1.min(room / step);
            }
        }
        (t0 <= t1).then(|| {
            let at = |t: f32| (p.0 + dx * t, p.1 + dy * t);
            (at(t0), at(t1))
        })
    }

    /// Stroke a polyline, split into one path per run that stays inside the area.
    fn stroke(
        &self,
        frame: &mut WidgetFrame,
        id: u64,
        mut points: Vec<(f32, f32)>,
        closed: bool,
        rgba: [f32; 4],
        width: f32,
    ) {
        if points.iter().all(|&(x, y)| {
            self.holds(RectDip {
                x,
                y,
                w: 0.0,
                h: 0.0,
            })
        }) {
            let b = bounds(&points);
            frame.add(WidgetElement::line(id, b, points, closed, rgba, width).parent(STAGE));
            return;
        }
        if closed && let Some(&first) = points.first() {
            points.push(first);
        }
        let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut open = false;
        for pair in points.windows(2) {
            let Some((p, q)) = self.segment(pair[0], pair[1]) else {
                open = false;
                continue;
            };
            match runs.last_mut() {
                Some(run) if open && p == pair[0] => run.push(q),
                _ => runs.push(vec![p, q]),
            }
            open = q == pair[1];
        }
        for (k, run) in runs.into_iter().enumerate() {
            let b = bounds(&run);
            let id = id | (k as u64) << 16;
            frame.add(WidgetElement::line(id, b, run, false, rgba, width).parent(STAGE));
        }
    }
}

fn draw_gantt(
    frame: &mut WidgetFrame,
    chart: &Gantt,
    names_width: f32,
    area: RectDip,
    ink: Ink,
    today: NaiveDate,
    chinese: bool,
) {
    let Some((start, end)) = chart.span() else {
        frame.add(
            WidgetElement::text(
                EMPTY_TITLE,
                area,
                if chinese {
                    "还没有任务"
                } else {
                    "No tasks yet"
                },
                design::BODY,
                400,
                ink.secondary(),
            )
            .parent(STAGE)
            .align(TextAlign::Center),
        );
        return;
    };
    let colors = ink.colors;
    let days = (end - start).num_days().max(1) as f32;
    let label_w = names_width.clamp(48.0, (area.w * 0.32).max(48.0)) + 8.0;
    let track = RectDip {
        x: area.x + label_w,
        y: area.y + 22.0,
        w: (area.w - label_w).max(0.0),
        h: (area.h - 22.0).max(0.0),
    };
    let x_of = |date: NaiveDate| track.x + (date - start).num_days() as f32 / days * track.w;
    // Ticks: Mondays for spans up to 12 weeks, else the first of each month.
    let weekly = days <= 84.0;
    let mut tick = start;
    let mut ticks = Vec::new();
    while tick < end && ticks.len() < 24 {
        let is_tick = if weekly {
            tick.weekday() == chrono::Weekday::Mon
        } else {
            tick.day() == 1
        };
        if is_tick || tick == start {
            ticks.push(tick);
        }
        tick = tick.succ_opt().unwrap_or(end);
    }
    let stride = ticks.len().div_ceil(8).max(1);
    let ticks: Vec<NaiveDate> = ticks.into_iter().step_by(stride).collect();
    for (i, &date) in ticks.iter().enumerate() {
        let x = x_of(date);
        let next = ticks.get(i + 1).map_or(track.x + track.w, |d| x_of(*d));
        let text = if weekly {
            format!("W{}", date.iso_week().week())
        } else if chinese {
            format!("{}月", date.month())
        } else {
            date.format("%b").to_string()
        };
        frame.add(
            WidgetElement::text(
                AXIS_LABEL | i as u64,
                RectDip {
                    x,
                    y: area.y,
                    w: (next - x).max(0.0),
                    h: 18.0,
                },
                text,
                design::CAPTION,
                400,
                ink.secondary(),
            )
            .parent(STAGE)
            .align(TextAlign::Center),
        );
    }
    // A section title takes its own row above the section's first task.
    let (mut rows, mut row_of, mut sections) = (0usize, Vec::new(), Vec::new());
    for (i, task) in chart.tasks.iter().enumerate() {
        if let Some(name) = &task.section
            && (i == 0 || chart.tasks[i - 1].section != task.section)
        {
            sections.push((rows, name));
            rows += 1;
        }
        row_of.push(rows);
        rows += 1;
    }
    let row_h = (track.h / rows.max(1) as f32).clamp(14.0, 32.0);
    let bar_h = (row_h - 8.0).max(8.0);
    for (k, &(row, name)) in sections.iter().enumerate() {
        let y = track.y + row as f32 * row_h;
        if y + row_h > track.y + track.h + 0.5 {
            break;
        }
        frame.add(
            WidgetElement::text(
                SECTION | k as u64,
                RectDip {
                    x: area.x,
                    y,
                    w: area.w,
                    h: row_h,
                },
                name,
                design::CAPTION,
                600,
                ink.secondary(),
            )
            .parent(STAGE)
            .align(TextAlign::MiddleLeading),
        );
    }
    for (i, task) in chart.tasks.iter().enumerate() {
        let y = track.y + row_of[i] as f32 * row_h;
        if y + row_h > track.y + track.h + 0.5 {
            break;
        }
        frame.add(
            WidgetElement::text(
                TASK_LABEL | i as u64,
                RectDip {
                    x: area.x,
                    y,
                    w: label_w - 8.0,
                    h: row_h,
                },
                &task.name,
                design::CAPTION,
                if task.critical { 600 } else { 400 },
                ink.text(),
            )
            .parent(STAGE)
            .align(TextAlign::MiddleLeading),
        );
        let x0 = x_of(task.start);
        let range = format!(
            "{}/{} – {}/{}",
            task.start.month(),
            task.start.day(),
            task.end.pred_opt().unwrap_or(task.end).month(),
            task.end.pred_opt().unwrap_or(task.end).day()
        );
        if task.milestone {
            let (cx, cy, r) = (x0, y + row_h / 2.0, bar_h / 2.0);
            let diamond = vec![(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)];
            frame.add(
                WidgetElement::line(
                    TASK_BAR | i as u64,
                    bounds(&diamond),
                    diamond,
                    true,
                    ink.line(paper::TERRACOTTA, colors.primary),
                    2.0,
                )
                .parent(STAGE),
            );
            frame.set_last_accessible_name(format!("{} {}", task.name, range));
            continue;
        }
        let w = (x_of(task.end) - x0).max(4.0);
        let (fill, text_ink) = if task.critical {
            (
                ink.surface(paper::TERRACOTTA),
                fade(colors.panel, ink.opacity),
            )
        } else if task.active {
            let fill = if colors.high_contrast {
                ink.surface(colors.accent_wash())
            } else {
                fade(
                    mix(colors.ground.unwrap_or(colors.subtle), colors.accent, 0.22),
                    ink.opacity,
                )
            };
            (fill, fade(colors.accent_ink, ink.opacity))
        } else if task.done {
            (ink.surface(paper::CARD), ink.secondary())
        } else {
            (ink.surface(paper::BAR), ink.text())
        };
        let show_range = Estimate.line_width(&range, 11.0) + 14.0 <= w && bar_h >= 14.0;
        frame.add(
            WidgetElement::text(
                TASK_BAR | i as u64,
                RectDip {
                    x: x0,
                    y: y + (row_h - bar_h) / 2.0,
                    w,
                    h: bar_h,
                },
                if show_range {
                    range.clone()
                } else {
                    String::new()
                },
                11.0,
                400,
                text_ink,
            )
            .parent(STAGE)
            .fill(Some(fill), bar_h / 2.0)
            .align(TextAlign::Center),
        );
        frame.set_last_accessible_name(format!("{} {}", task.name, range));
    }
    if (start..end).contains(&today) {
        let x = x_of(today);
        let points = vec![(x, track.y - 4.0), (x, track.y + track.h)];
        frame.add(
            WidgetElement::line(
                TODAY,
                bounds(&points),
                points,
                false,
                ink.line(paper::TERRACOTTA, colors.primary),
                1.5,
            )
            .parent(STAGE),
        );
        frame.set_last_accessible_name(if chinese { "今天" } else { "Today" }.into());
    }
}

/// Height of the banner that reports an error or the first warning.
const BANNER_H: f32 = 76.0;
const BANNER_COMPACT_H: f32 = 44.0;

fn banner_height(problem: &Diagnostic) -> f32 {
    if problem.line == 0 {
        BANNER_COMPACT_H
    } else {
        BANNER_H
    }
}

/// A banner for one diagnostic (`more` further warnings are counted in its title).
fn draw_banner(
    frame: &mut WidgetFrame,
    problem: &Diagnostic,
    more: usize,
    banner: RectDip,
    colors: Colors,
    chinese: bool,
) {
    let (wash, warning) = if colors.high_contrast {
        (colors.subtle, colors.primary)
    } else {
        (
            colors.tone_surface(paper::WARNING_WASH),
            colors.paper_ink(paper::WARNING_INK),
        )
    };
    let fatal = problem.severity == Severity::Error;
    frame.add(
        WidgetElement::text(BANNER, banner, "", design::BODY, 400, warning)
            .parent(STAGE)
            .role(if fatal { "alert" } else { "status" })
            .fill(Some(wash), design::CARD_RADIUS),
    );
    let mut headline = match (problem.line, chinese) {
        (0, _) => problem.message(chinese),
        (line, true) => format!("第 {line} 行：{}", problem.message(true)),
        (line, false) => format!("Line {line}: {}", problem.message(false)),
    };
    match (more, chinese) {
        (0, _) => {}
        (n, true) => headline.push_str(&format!("（另有 {n} 条提示）")),
        (n, false) => headline.push_str(&format!(" (+{n} more)")),
    }
    frame.set_last_accessible_name(headline.clone());
    frame.add(
        WidgetElement::text(
            BANNER_TITLE,
            RectDip {
                x: banner.x + 14.0,
                y: banner.y + 10.0,
                w: (banner.w - 28.0).max(0.0),
                h: 22.0,
            },
            headline,
            design::BODY,
            600,
            warning,
        )
        .parent(BANNER)
        .align(TextAlign::MiddleLeading),
    );
    if problem.line > 0 {
        frame.add(
            WidgetElement::text(
                BANNER_LINE,
                RectDip {
                    x: banner.x + 14.0,
                    y: banner.y + 38.0,
                    w: (banner.w - 28.0).max(0.0),
                    h: 22.0,
                },
                format!("{} │ {}", problem.line, problem.text),
                design::CAPTION,
                400,
                colors.secondary,
            )
            .parent(BANNER)
            .align(TextAlign::MiddleLeading),
        );
    }
}

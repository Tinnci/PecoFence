//! Shared paper-widget frame, motion, palette, and header builders.

use crate::paper_theme;
use pecofence_plugin_api::design::motion::{self, Curve};
use pecofence_plugin_api::design::{self, ContentScale, LayoutTracker};
use pecofence_plugin_api::paper::srgb;
use pecofence_plugin_api::scene::{NodeStyle, Scene, SceneNode};
use pecofence_plugin_api::*;
use std::time::{Duration, Instant};

/// Wake interval while a tween runs; the host clamps wakes to at least 10 ms.
pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// One-shot Fluent tween driven by provider wakes. Providers start one in response to
/// input and request [`FRAME_INTERVAL`] wakes until it is done; no tween is created when
/// the user has turned animation effects off, so the end state is drawn directly.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tween {
    pub(crate) start: Instant,
    duration: Duration,
    curve: Curve,
}

impl Tween {
    pub(crate) fn start(duration: Duration, curve: Curve, enabled: bool) -> Option<Self> {
        enabled.then(|| Self {
            start: Instant::now(),
            duration,
            curve,
        })
    }

    /// Eased progress in `0..=1`.
    pub(crate) fn progress(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32().max(f32::EPSILON);
        motion::ease(self.curve, t)
    }

    pub(crate) fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.duration
    }
}

pub(crate) fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

pub(crate) fn lerp_color(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| lerp(from[i], to[i], t).clamp(0.0, 1.0))
}

pub(crate) fn fade(color: [f32; 4], opacity: f32) -> [f32; 4] {
    [
        color[0],
        color[1],
        color[2],
        (color[3] * opacity).clamp(0.0, 1.0),
    ]
}

/// Warm paper palette for the note, TODO and calendar widgets. Every text pair
/// meets 4.5:1 on both the ground and the card; terracotta fills carry cream ink.
/// The shared tones live in `pecofence_plugin_api::paper`; the rest are widget-only.
pub(crate) mod paper {
    use super::srgb;
    pub(crate) use pecofence_plugin_api::paper::{CARD, CREAM, GROUND, TERRACOTTA};

    #[cfg(test)]
    pub(crate) use pecofence_plugin_api::paper::{INK, INK_SECONDARY, TERRACOTTA_INK};
    /// Diagram stage, a shade under the card, and the surfaces drawn on it.
    pub(crate) const STAGE: [f32; 4] = srgb(0xEF, 0xE8, 0xDB);
    pub(crate) const SHAPE: [f32; 4] = srgb(0xFF, 0xFC, 0xF6);
    pub(crate) const SHAPE_LINE: [f32; 4] = srgb(0xC9, 0xBC, 0xA6);
    pub(crate) const LINK: [f32; 4] = srgb(0x7E, 0x73, 0x64);
    pub(crate) const BAR: [f32; 4] = srgb(0xE0, 0xD5, 0xC2);
    pub(crate) const WARNING_WASH: [f32; 4] = srgb(0xF7, 0xE9, 0xCF);
    pub(crate) const WARNING_INK: [f32; 4] = srgb(0x7A, 0x4F, 0x00);
}

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) high_contrast: bool,
    pub(crate) primary: [f32; 4],
    pub(crate) secondary: [f32; 4],
    /// Solid emphasis fills (today, progress, checked boxes).
    pub(crate) accent: [f32; 4],
    /// Accent used as text, darker where the fill would not reach 4.5:1.
    pub(crate) accent_ink: [f32; 4],
    pub(crate) subtle: [f32; 4],
    /// Ink on solid accent fills.
    pub(crate) panel: [f32; 4],
    pub(crate) faint_ink: [f32; 4],
    /// Widget-owned background; `None` draws on the fence's own material.
    pub(crate) ground: Option<[f32; 4]>,
}

impl Colors {
    /// Accent wash for emphasis fills; high contrast keeps the opaque subtle surface.
    pub(crate) fn accent_wash(&self) -> [f32; 4] {
        if self.high_contrast {
            self.subtle
        } else {
            let alpha = if self.ground.is_some() { 0.14 } else { 0.22 };
            [self.accent[0], self.accent[1], self.accent[2], alpha]
        }
    }

    /// Ink for content that is present but out of focus, such as adjacent-month
    /// dates. High contrast keeps the opaque system color.
    pub(crate) fn faint(&self) -> [f32; 4] {
        self.faint_ink
    }

    /// Foreground, fill and pill radius for a button of height `h` (logical DIPs).
    pub(crate) fn button(
        &self,
        kind: design::ButtonKind,
        h: f32,
    ) -> ([f32; 4], Option<[f32; 4]>, f32) {
        use design::ButtonKind::*;
        let (foreground, fill) = match kind {
            Accent => (self.accent_ink, Some(self.accent_wash())),
            Subtle => (self.primary, Some(self.subtle)),
            Flat => (self.primary, None),
        };
        (foreground, fill, design::pill_radius(h))
    }

    /// Host theme colors: the clock draws directly on the fence material.
    pub(crate) fn from_theme(theme: Option<&ThemeSnapshot>) -> Self {
        let fallback = ThemeSnapshot::dark();
        let theme = theme.unwrap_or(&fallback);
        let secondary = theme.text_secondary;
        Self {
            high_contrast: theme.high_contrast,
            primary: theme.text_primary,
            secondary,
            accent: theme.accent,
            accent_ink: theme.accent,
            subtle: theme.surface_subtle,
            panel: theme.surface_panel,
            faint_ink: if theme.high_contrast {
                secondary
            } else {
                fade(secondary, 0.5)
            },
            ground: None,
        }
    }

    /// Warm paper colors for the note, TODO and calendar widgets. High contrast
    /// keeps the system palette so user-chosen contrast colors always win.
    pub(crate) fn paper(theme: Option<&ThemeSnapshot>) -> Self {
        if theme.is_some_and(|theme| theme.high_contrast) {
            return Self::from_theme(theme);
        }
        paper_theme::resolve(theme)
    }
}

/// Segoe Fluent Icons code points used by the local widgets.
pub(crate) mod glyph {
    pub(crate) const ADD: char = '\u{E710}';
    pub(crate) const BROOM: char = '\u{EA99}';
    pub(crate) const CALENDAR_DAY: char = '\u{E8BF}';
    pub(crate) const COLOR: char = '\u{E790}';
    pub(crate) const EDIT: char = '\u{E70F}';
    pub(crate) const UNDO: char = '\u{E7A7}';
    pub(crate) const CHEVRON_LEFT: char = '\u{E76B}';
    pub(crate) const CHEVRON_RIGHT: char = '\u{E76C}';
    pub(crate) const CHECKBOX: char = '\u{E739}';
    pub(crate) const CHECKBOX_CHECKED: char = '\u{E73D}';
    pub(crate) const CHECKLIST: char = '\u{E9D5}';
    pub(crate) const QUICK_NOTE: char = '\u{E70B}';
}

/// One look for every native text field the widgets open: the field is a card-shaped
/// surface laid over the element being edited, the text sits exactly where the widget
/// renders it (`padding` inside `field`), and a 2 DIP accent underline marks it as
/// the active field (Fluent text box focus). `field` and `padding` are logical DIPs.
pub(crate) fn input_field(
    scale: ContentScale,
    field: RectDip,
    padding: [f32; 4],
    colors: Colors,
    background: [f32; 4],
    font: TextInputFont,
    radius: f32,
    placeholder: Option<&'static str>,
) -> TextInputStyle {
    let (foreground, background) = colors.input_palette(background);
    TextInputStyle {
        bounds: scale.rect(field),
        foreground,
        background,
        font_size: scale.value(design::BODY),
        font,
        padding: padding.map(|p| scale.value(p)),
        radius: scale.value(radius),
        accent: Some(if colors.high_contrast {
            colors.primary
        } else {
            colors.accent
        }),
        placeholder,
    }
}

/// Node id of the paper ground; clear of control, task (bit 63) and date (bits 32–33) ids.
pub(crate) const BACKGROUND: u64 = 1 << 62;

/// Node id of the header summary; clear of every widget's control ids.
pub(crate) const HEADER_META: u64 = 20;

/// Below this logical height a widget draws its one-line capsule summary
/// (DeskBox capsules) instead of a clipped full layout.
pub(crate) const CAPSULE_HEIGHT: f32 = 120.0;

/// Single-line capsule: an optional leading control and a summary that fills the rest.
pub(crate) fn build_capsule(
    frame: &mut WidgetFrame,
    summary: String,
    action: Option<u64>,
    surface: Option<[f32; 4]>,
    colors: Colors,
) {
    let v = frame.viewport;
    let rect = RectDip {
        x: v.x + 8.0,
        y: v.y + 6.0,
        w: (v.w - 16.0).max(0.0),
        h: (v.h - 12.0).max(0.0),
    };
    let mut element = WidgetElement::text(1, rect, "", design::BODY, 400, colors.primary).fill(
        surface,
        design::pill_radius(rect.h).min(design::CARD_RADIUS * 2.0),
    );
    if action.is_some() {
        element = element.role("button").action(action);
    }
    frame.add(element);
    frame.set_last_accessible_name(summary.clone());
    frame.add(
        WidgetElement::text(
            2,
            RectDip {
                x: rect.x + 12.0,
                w: (rect.w - 24.0).max(0.0),
                ..rect
            },
            summary,
            design::BODY,
            400,
            colors.primary,
        )
        .parent(1)
        .align(TextAlign::MiddleLeading),
    );
}

/// Top of the content area below the shared title/meta header.
pub(crate) const CONTENT_TOP: f32 = 66.0;

/// Named component input keeps layout, appearance and action intent explicit.
/// The caller declares stable identity; this preparation-time adapter applies content scaling.
pub(crate) struct WidgetElement<'a> {
    id: u64,
    parent: Option<u64>,
    rect: RectDip,
    text: String,
    size: f32,
    weight: u16,
    foreground: [f32; 4],
    fill: Option<[f32; 4]>,
    radius: f32,
    action: Option<u64>,
    role: &'a str,
    font: Option<FontRole>,
    align: TextAlign,
    /// Polyline in the same logical coordinates as `rect`, stroked instead of filled.
    path: Option<(Vec<(f32, f32)>, bool, pecofence_plugin_api::StrokeStyle)>,
}

impl<'a> WidgetElement<'a> {
    /// Plain, non-interactive text; the builder methods add surface and intent.
    pub(crate) fn text(
        id: u64,
        rect: RectDip,
        text: impl Into<String>,
        size: f32,
        weight: u16,
        foreground: [f32; 4],
    ) -> Self {
        Self {
            id,
            parent: None,
            rect,
            text: text.into(),
            size,
            weight,
            foreground,
            fill: None,
            radius: 0.0,
            action: None,
            role: "text",
            font: None,
            align: TextAlign::TopLeading,
            path: None,
        }
    }

    /// A stroked line or closed outline; never hit-tested. `rect` should bound it.
    pub(crate) fn line(
        id: u64,
        rect: RectDip,
        points: Vec<(f32, f32)>,
        closed: bool,
        rgba: [f32; 4],
        width: f32,
    ) -> Self {
        // Straight lines have an empty box, which the painter skips and clips to
        // nothing; pad it by the stroke so the whole line and its caps are kept.
        let pad = width.max(1.0) + 1.0;
        let rect = RectDip {
            x: rect.x - pad,
            y: rect.y - pad,
            w: rect.w + pad * 2.0,
            h: rect.h + pad * 2.0,
        };
        let mut element = Self::text(id, rect, "", design::BODY, 400, rgba).role("presentation");
        element.path = Some((
            points,
            closed,
            pecofence_plugin_api::StrokeStyle { rgba, width },
        ));
        element
    }

    pub(crate) fn role(mut self, role: &'a str) -> Self {
        self.role = role;
        self
    }

    pub(crate) fn parent(mut self, parent: u64) -> Self {
        self.parent = Some(parent);
        self
    }

    pub(crate) fn fill(mut self, fill: Option<[f32; 4]>, radius: f32) -> Self {
        self.fill = fill;
        self.radius = radius;
        self
    }

    pub(crate) fn action(mut self, action: Option<u64>) -> Self {
        self.action = action;
        self
    }

    pub(crate) fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    /// Render the text with the system icon font instead of the text ramp.
    pub(crate) fn icon(mut self) -> Self {
        self.font = Some(FontRole::Icons);
        self
    }

    /// Render the text with the serif title face.
    pub(crate) fn serif(mut self) -> Self {
        self.font = Some(FontRole::Serif);
        self
    }

    /// Render the text with an explicit font role.
    pub(crate) fn font(mut self, role: FontRole) -> Self {
        self.font = Some(role);
        self
    }
}

pub(crate) struct WidgetFrame {
    pub(crate) identity: FrameIdentity,
    pub(crate) viewport: RectDip,
    pub(crate) clip: RectDip,
    pub(crate) scale: ContentScale,
    pub(crate) nodes: Vec<SceneNode>,
    /// Default role for text without an explicit font: the Segoe ramp, or the
    /// paper body face once [`WidgetFrame::ground`] paints a paper ground.
    pub(crate) body_font: Option<FontRole>,
}

impl WidgetFrame {
    pub(crate) fn new(
        mount_key: MountKey,
        frame_revision: u64,
        layout_revision: u64,
        input: FrameInput,
    ) -> Self {
        Self {
            identity: FrameIdentity {
                mount_key,
                frame_revision,
                layout_revision,
                theme_epoch: input.theme_epoch,
                device_epoch: input.device_epoch,
            },
            viewport: ContentScale::new(input.viewport, input.text_scale).logical_viewport(),
            clip: input.viewport,
            scale: ContentScale::new(input.viewport, input.text_scale),
            nodes: Vec::new(),
            body_font: None,
        }
    }

    pub(crate) fn finish(self, tracker: &mut LayoutTracker) -> Result<Scene> {
        let scene = Scene::new(self.identity, self.clip, self.nodes)?;
        let revision = tracker.update(scene.hit_tree(), self.identity.layout_revision)?;
        Ok(scene.with_layout_revision(revision))
    }

    pub(crate) fn set_last_accessible_name(&mut self, name: String) {
        if let Some(node) = self.nodes.last_mut() {
            node.name = name;
        }
    }

    pub(crate) fn add(&mut self, element: WidgetElement<'_>) {
        let WidgetElement {
            id,
            parent,
            rect,
            text,
            size,
            weight,
            foreground,
            fill,
            radius,
            action,
            role,
            font,
            align,
            path,
        } = element;
        let font = font.or(self.body_font).unwrap_or(if size < design::BODY {
            FontRole::Small
        } else if size >= 28.0 {
            FontRole::Display
        } else {
            FontRole::Text
        });
        let rect = self.scale.rect(rect);
        let size = self.scale.value(size);
        let radius = self.scale.value(radius);
        let (path, stroke) = match path {
            Some((points, closed, stroke)) => (
                Some(pecofence_plugin_api::Path {
                    points: points
                        .into_iter()
                        .map(|(x, y)| {
                            let p = self.scale.rect(RectDip {
                                x,
                                y,
                                w: 0.0,
                                h: 0.0,
                            });
                            pecofence_plugin_api::PointDip { x: p.x, y: p.y }
                        })
                        .collect(),
                    closed,
                }),
                Some(pecofence_plugin_api::StrokeStyle {
                    rgba: stroke.rgba,
                    width: self.scale.value(stroke.width),
                }),
            ),
            None => (None, None),
        };
        self.nodes.push(SceneNode {
            id,
            parent,
            rect,
            role: role.into(),
            name: text.clone(),
            text,
            action,
            style: NodeStyle {
                stroke,
                size,
                font,
                weight,
                foreground,
                fill,
                radius,
                text_inset: [0.0, 0.0],
                align,
                path,
            },
        });
    }

    /// Paint the widget's own ground behind everything else, when its palette has one.
    /// A paper ground also switches the frame's default text to the paper body face.
    pub(crate) fn ground(&mut self, colors: Colors) {
        let Some(ground) = colors.ground else {
            return;
        };
        self.body_font = Some(FontRole::PaperBody);
        let v = self.viewport;
        self.add(
            WidgetElement::text(BACKGROUND, v, "", design::BODY, 400, colors.primary)
                .role("presentation")
                .fill(Some(ground), design::CARD_RADIUS),
        );
    }

    /// Pill button with centered content. A `None` action renders it disabled.
    pub(crate) fn button(
        &mut self,
        id: u64,
        rect: RectDip,
        content: Control<'_>,
        kind: design::ButtonKind,
        action: Option<u64>,
        colors: Colors,
    ) {
        let (mut foreground, mut fill, radius) = colors.button(kind, rect.h);
        if action.is_none() {
            foreground = colors.faint();
            fill = fill.map(|_| colors.subtle);
        }
        let element = match content {
            Control::Text(label) => WidgetElement::text(
                id,
                rect,
                label,
                design::BODY,
                if kind == design::ButtonKind::Accent {
                    600
                } else {
                    400
                },
                foreground,
            ),
            Control::Icon(glyph, _) => WidgetElement::text(
                id,
                rect,
                glyph,
                (rect.h * 0.5).clamp(12.0, 16.0),
                400,
                foreground,
            )
            .icon(),
        };
        self.add(
            element
                .role("button")
                .fill(fill, radius)
                .action(action)
                .align(TextAlign::Center),
        );
        if let Control::Icon(_, name) = content {
            self.set_last_accessible_name(name.into());
        }
    }
}

/// Visible content of a button: a text label, or an icon glyph with its accessible name.
#[derive(Clone, Copy)]
pub(crate) enum Control<'a> {
    Text(&'a str),
    Icon(char, &'a str),
}

pub(crate) struct HeaderAction<'a> {
    pub(crate) id: u64,
    pub(crate) content: Control<'a>,
    pub(crate) kind: design::ButtonKind,
    pub(crate) action: Option<u64>,
    pub(crate) width: f32,
}

/// Shared header for local widgets: title with a one-line summary below it, and
/// right-aligned actions laid out left to right in the given order.
pub(crate) fn build_panel_header(
    frame: &mut WidgetFrame,
    title: impl Into<String>,
    meta: impl Into<String>,
    actions: &[HeaderAction<'_>],
    colors: Colors,
) {
    const GAP: f32 = 4.0;
    let v = frame.viewport;
    let right = v.x + v.w - design::CONTENT_INSET;
    let actions_width =
        actions.iter().map(|a| a.width).sum::<f32>() + GAP * actions.len().saturating_sub(1) as f32;
    let text_width = (right - actions_width - 8.0 - (v.x + design::CONTENT_INSET)).max(0.0);
    frame.add(
        WidgetElement::text(
            1,
            RectDip {
                x: v.x + design::CONTENT_INSET,
                y: v.y + 8.0,
                w: text_width,
                h: 34.0,
            },
            title,
            design::TITLE,
            600,
            colors.primary,
        )
        .serif()
        .role("heading")
        .align(TextAlign::MiddleLeading),
    );
    frame.add(
        WidgetElement::text(
            HEADER_META,
            RectDip {
                x: v.x + design::CONTENT_INSET,
                y: v.y + 42.0,
                w: (v.w - design::CONTENT_INSET * 2.0).max(0.0),
                h: 20.0,
            },
            meta,
            design::CAPTION,
            400,
            colors.secondary,
        )
        .align(TextAlign::MiddleLeading),
    );
    let mut x = (right - actions_width).max(v.x + design::CONTENT_INSET);
    for action in actions {
        frame.button(
            action.id,
            RectDip {
                x,
                y: v.y + 10.0,
                w: action.width,
                h: design::CONTROL_HEIGHT,
            },
            action.content,
            action.kind,
            action.action,
            colors,
        );
        x += action.width + GAP;
    }
}

/// Time and date strings for the clock; the 12-hour marker leads the date line so
/// the numerals stay one clean run.

#[cfg(test)]
pub(crate) fn test_frame(
    frame_revision: u64,
    layout_revision: u64,
    input: FrameInput,
) -> WidgetFrame {
    WidgetFrame::new(
        MountKey {
            instance: InstanceKey {
                id: 1,
                activation: 1,
            },
            generation: 1,
        },
        frame_revision,
        layout_revision,
        input,
    )
}

/// Every interactive control stays inside the panel and no two controls share pixels.
#[cfg(test)]
pub(crate) fn assert_controls_fit(scene: &Scene) {
    let viewport = scene.viewport();
    let hits = scene.hit_tree();
    for (i, a) in hits.iter().enumerate() {
        assert!(
            design::control_visible(a.rect, viewport),
            "control {} at {:?} leaves {:?}",
            a.id,
            a.rect,
            viewport
        );
        for b in &hits[i + 1..] {
            let overlap = a.rect.x < b.rect.x + b.rect.w - 0.01
                && b.rect.x < a.rect.x + a.rect.w - 0.01
                && a.rect.y < b.rect.y + b.rect.h - 0.01
                && b.rect.y < a.rect.y + a.rect.h - 0.01;
            assert!(!overlap, "controls {} and {} overlap", a.id, b.id);
        }
    }
}

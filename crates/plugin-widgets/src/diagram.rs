//! Diagram widget: Mermaid text drawn natively as scene nodes (Pele-style), so the
//! result is crisp at any DPI, themed by the paper palette and readable by UIA.

use super::{
    CAPSULE_HEIGHT, CONTENT_TOP, Colors, Control, FRAME_INTERVAL, HEADER_META, HeaderAction, Tween,
    WidgetElement, WidgetFrame, build_capsule, build_panel_header, fade, glyph, paper,
};
use chrono::{Datelike, Local, NaiveDate};
use pecofence_mermaid::{
    self as mermaid, Diagnostic, Diagram, Estimate, FlowLayout, Flowchart, Gantt, Parsed, Severity,
    Shape, Stroke, TextMeasure,
};
use pecofence_plugin_api::design;
use pecofence_plugin_api::design::motion::{self, Curve};
use pecofence_plugin_api::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod render;
#[cfg(test)]
mod tests;

use render::{View, build_diagram};

pub const DIAGRAM_PROVIDER: &str = "pecofence.diagram";
const EDIT: u64 = 1;
const UNDO: u64 = 2;
const MAX_SOURCE_UNITS: usize = 16 * 1024;

// Scene ids: fixed chrome below 100, diagram parts in their own 32-bit blocks.
const STAGE: u64 = 4;
const EMPTY_TITLE: u64 = 9;
const EMPTY_HINT: u64 = 10;
const BANNER: u64 = 11;
const BANNER_TITLE: u64 = 12;
const BANNER_LINE: u64 = 13;
const CLIPPED: u64 = 14;
const EDGE: u64 = 5 << 32;
const ARROW: u64 = 6 << 32;
const EDGE_LABEL: u64 = 7 << 32;
const NODE: u64 = 8 << 32;
const NODE_OUTLINE: u64 = 9 << 32;
const AXIS_LABEL: u64 = 10 << 32;
const TASK_LABEL: u64 = 11 << 32;
const TASK_BAR: u64 = 12 << 32;
const TODAY: u64 = 13 << 32;
const CLUSTER: u64 = 14 << 32;
const CLUSTER_OUTLINE: u64 = 15 << 32;
const CLUSTER_TITLE: u64 = 16 << 32;
const SECTION: u64 = 17 << 32;

/// Starting point offered when a new diagram opens its editor.
pub fn diagram_template(chinese: bool) -> &'static str {
    if chinese {
        "flowchart LR\n  A[需求冻结] --> SYS[SYS 开发]\n  A --> VND[VND 开发]\n  SYS --> I[集成]\n  VND --> I\n  I --> V[验证]\n"
    } else {
        "flowchart LR\n  A[Freeze scope] --> SYS[SYS build]\n  A --> VND[Vendor build]\n  SYS --> I[Integrate]\n  VND --> I\n  I --> V[Verify]\n"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct DiagramConfig {
    source: String,
}

fn validate_source(source: &str) -> Result<()> {
    if source.encode_utf16().count() > MAX_SOURCE_UNITS || source.contains('\0') {
        return Err(Error::Invalid(
            "diagram source exceeds 16384 UTF-16 units or contains NUL".into(),
        ));
    }
    Ok(())
}

fn parse_config(config: &PanelConfig) -> Result<DiagramConfig> {
    if config.version != 1 || config.bytes.len() > 96 * 1024 {
        return Err(Error::Invalid(
            "unsupported or oversized diagram configuration".into(),
        ));
    }
    let value: DiagramConfig =
        serde_json::from_slice(&config.bytes).map_err(|error| Error::Invalid(error.to_string()))?;
    validate_source(&value.source)?;
    Ok(value)
}

/// Smallest drawing scale, so 13 DIP node labels never draw below 9 DIP. Text and
/// geometry share one scale; a chart that would need less is clipped instead.
const MIN_SCALE: f32 = 0.7;

/// Parsed source plus the layout derived from it, rebuilt only when the text changes.
struct Rendered {
    diagram: Diagram,
    /// Non-fatal problems from the same parse, shown in the banner over the drawing.
    warnings: Vec<Diagnostic>,
    flow: Option<FlowLayout>,
    /// Gantt: width of the longest task name at the caption size.
    names_width: f32,
}

impl Rendered {
    fn new(Parsed { diagram, warnings }: Parsed, measure: &dyn TextMeasure) -> Self {
        let (flow, names_width) = match &diagram {
            Diagram::Flowchart(chart) => (Some(mermaid::layout_flowchart(chart, measure)), 0.0),
            Diagram::Gantt(chart) => (
                None,
                chart
                    .tasks
                    .iter()
                    .map(|t| measure.line_width(&t.name, design::CAPTION))
                    .fold(0.0, f32::max),
            ),
        };
        Self {
            diagram,
            warnings,
            flow,
            names_width,
        }
    }
}

/// DirectWrite widths from the host's render service, in the paper body face the
/// diagram draws with; the estimate stands in when the service is unavailable.
struct HostMeasure<'a>(&'a Capability<dyn RenderService>);

impl TextMeasure for HostMeasure<'_> {
    fn line_width(&self, text: &str, size: f32) -> f32 {
        let spec = TextSpec {
            text: text.into(),
            size_dip: size,
            weight: 400,
            font: FontRole::PaperBody,
            align: TextAlign::TopLeading,
        };
        self.0
            .with(|render| render.measure(&spec, 10_000.0))
            .map_or_else(|_| Estimate.line_width(text, size), |m| m.width)
    }
}

pub struct DiagramPlugin;

impl PanelProvider for DiagramPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        crate::widget_descriptor(DIAGRAM_PROVIDER, "图表", true)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        parse_config(config).map(|_| ())
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        let config = parse_config(&input.config)?;
        let mut widget = DiagramWidget {
            theme: ctx.theme.with(|service| service.snapshot()).ok(),
            ctx,
            key: input.key,
            mount: None,
            config: DiagramConfig::default(),
            rendered: None,
            error: None,
            undo: None,
            appear: None,
            chinese: true,
            revision: 0,
            frame_revision: 0,
            layout_tracker: design::LayoutTracker::default(),
            stopped: false,
            field: None,
        };
        widget.load(config);
        Ok(Box::new(widget))
    }
}

struct DiagramWidget {
    ctx: PluginContext,
    key: InstanceKey,
    mount: Option<MountKey>,
    config: DiagramConfig,
    /// Last source that parsed; kept on screen (dimmed) while the text has an error.
    rendered: Option<Rendered>,
    error: Option<Diagnostic>,
    undo: Option<String>,
    appear: Option<Tween>,
    chinese: bool,
    theme: Option<Arc<ThemeSnapshot>>,
    revision: u64,
    frame_revision: u64,
    layout_tracker: design::LayoutTracker,
    stopped: bool,
    /// Source editor field from the last frame: the stage, as a code page.
    field: Option<TextInputStyle>,
}

/// The stage the diagram is drawn on (also the source editor's field).
fn stage_rect(v: RectDip) -> RectDip {
    RectDip {
        x: v.x + design::CONTENT_INSET,
        y: v.y + CONTENT_TOP,
        w: (v.w - design::CONTENT_INSET * 2.0).max(0.0),
        h: (v.h - CONTENT_TOP - design::CONTENT_INSET).max(0.0),
    }
}

/// Mermaid is code: edit it in place over the stage, in a monospace face on the
/// lighter "page" surface the diagram's shapes use, padded like the diagram area.
fn source_field(frame: &WidgetFrame, colors: Colors) -> TextInputStyle {
    let v = frame.viewport;
    let field = if v.h < CAPSULE_HEIGHT {
        RectDip {
            x: v.x + 8.0,
            y: v.y + 6.0,
            w: (v.w - 16.0).max(1.0),
            h: (v.h - 12.0).max(1.0),
        }
    } else {
        stage_rect(v)
    };
    let page = colors.input_surface();
    super::input_field(
        frame.scale,
        field,
        [14.0, 12.0, 14.0, 12.0],
        colors,
        page,
        TextInputFont::Mono,
        design::CARD_RADIUS,
        None,
    )
}

impl DiagramWidget {
    fn load(&mut self, config: DiagramConfig) {
        if config.source.trim().is_empty() {
            self.rendered = None;
            self.error = None;
        } else {
            match mermaid::parse(&config.source) {
                Ok(parsed) => {
                    let measure = HostMeasure(&self.ctx.render);
                    self.rendered = Some(Rendered::new(parsed, &measure));
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
        }
        self.config = config;
    }

    fn redraw(&mut self) -> PanelUpdate {
        self.revision = self.revision.saturating_add(1);
        PanelUpdate {
            commands: vec![HostCommand::Invalidate],
            relayout: false,
        }
    }

    fn change(&mut self, source: String) -> Result<PanelUpdate> {
        validate_source(&source)?;
        if source == self.config.source {
            return Ok(PanelUpdate::default());
        }
        let config = DiagramConfig { source };
        let bytes: Arc<[u8]> = serde_json::to_vec(&config)
            .map_err(|error| Error::Backend(error.to_string()))?
            .into();
        parse_config(&PanelConfig {
            version: 1,
            bytes: bytes.clone(),
        })?;
        let previous = self.config.source.clone();
        self.load(config);
        self.undo = Some(previous);
        let animations = self.theme.as_ref().is_none_or(|theme| theme.animations);
        self.appear = Tween::start(motion::NORMAL, Curve::Decelerate, animations);
        let mut update = self.redraw();
        update.commands.push(HostCommand::PersistConfig(bytes));
        Ok(update)
    }
}

impl PanelInstance for DiagramWidget {
    fn initial_presentation(&self) -> Presentation {
        Presentation::Compact
    }

    fn mount(&mut self, ctx: MountContext) -> Result<()> {
        crate::bind_mount(self.key, &mut self.mount, ctx, "diagram")
    }

    fn event(&mut self, event: PanelEvent) -> Result<PanelUpdate> {
        if self.stopped {
            return Err(Error::Closed);
        }
        match event {
            PanelEvent::ThemeChanged { .. } => {
                self.theme = crate::read_theme(&self.ctx);
                Ok(self.redraw())
            }
            PanelEvent::Wake => Ok(self.redraw()),
            PanelEvent::Invoke { action: EDIT, .. } => Ok(PanelUpdate {
                commands: vec![HostCommand::RequestTextInput {
                    action: EDIT,
                    initial: if self.config.source.trim().is_empty() {
                        diagram_template(self.chinese).to_string()
                    } else {
                        self.config.source.clone()
                    },
                    multiline: true,
                    style: self.field,
                }],
                relayout: false,
            }),
            PanelEvent::TextSubmitted { action: EDIT, text } => {
                self.change(text.replace("\r\n", "\n").replace('\r', "\n"))
            }
            PanelEvent::Invoke { action: UNDO, .. } => match self.undo.clone() {
                Some(previous) => {
                    let update = self.change(previous)?;
                    self.undo = None;
                    Ok(update)
                }
                None => Ok(PanelUpdate::default()),
            },
            _ => Ok(PanelUpdate::default()),
        }
    }

    fn prepare_frame(&mut self, input: FrameInput) -> Result<Rc<dyn PreparedFrame>> {
        let mount = self.mount.ok_or(Error::Closed)?;
        self.frame_revision = self.frame_revision.checked_add(1).ok_or(Error::Exhausted)?;
        self.chinese = input.locale.starts_with("zh");
        let now = Instant::now();
        if self.appear.is_some_and(|tween| tween.done(now)) {
            self.appear = None;
        }
        let mut frame = WidgetFrame::new(mount, self.frame_revision, self.revision, input);
        self.field = Some(source_field(&frame, Colors::paper(self.theme.as_deref())));
        build_diagram(
            &mut frame,
            &View {
                empty: self.config.source.trim().is_empty(),
                rendered: self.rendered.as_ref(),
                error: self.error.as_ref(),
                can_undo: self.undo.is_some(),
                appear: self.appear.map_or(1.0, |tween| tween.progress(now)),
                today: Local::now().date_naive(),
            },
            Colors::paper(self.theme.as_deref()),
            self.chinese,
        );
        let frame = frame.finish(&mut self.layout_tracker)?;
        Ok(Rc::new(frame))
    }

    fn unmount(&mut self, key: MountKey) {
        if self.mount == Some(key) {
            self.mount = None;
        }
    }

    fn begin_stop(&mut self, _: StopReason) {
        self.stopped = true;
        self.mount = None;
    }

    fn next_wake_after(&self) -> Option<Duration> {
        (!self.stopped && self.appear.is_some()).then_some(FRAME_INTERVAL)
    }
}

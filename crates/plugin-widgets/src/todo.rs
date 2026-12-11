//! Local TODO panel. Tasks live in the provider-owned JSON saved with its fence.

use super::{
    CAPSULE_HEIGHT, CONTENT_TOP, Colors, Control, HeaderAction, WidgetFrame, build_capsule,
    build_panel_header, glyph,
};
use super::{FRAME_INTERVAL, Tween, WidgetElement, fade, lerp};
use pecofence_plugin_api::design;
use pecofence_plugin_api::design::motion::{self, Curve};
use pecofence_plugin_api::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

mod layout;
#[cfg(test)]
mod tests;

use layout::{LIST_TOP, ROW_HEIGHT, ROW_PITCH, build_todo, display_order, page_capacity};

pub const TODO_PROVIDER: &str = "pecofence.todo";
const ADD: u64 = 1;
const CLEAR_DONE: u64 = 2;
const PREVIOUS_PAGE: u64 = 3;
const NEXT_PAGE: u64 = 4;
const UNDO: u64 = 5;
const TASK_BASE: u64 = 1_000;
const EDIT_BASE: u64 = 2_000;
const MAX_TASKS: usize = 128;
// Upper bit separates task controls from fixed scene controls; two low bits identify row parts.
const MAX_TASK_ID: u64 = (1 << 61) - 1;
const MAX_TITLE_CHARS: usize = 160;
const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TodoConfig {
    pub next_id: u64,
    pub tasks: Vec<TodoTask>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTask {
    #[serde(default)]
    pub id: u64,
    pub title: String,
    pub done: bool,
}

impl Default for TodoConfig {
    fn default() -> Self {
        Self {
            next_id: 1,
            tasks: Vec::new(),
        }
    }
}

fn normalize_ids(config: &mut TodoConfig) -> Result<()> {
    let mut used = std::collections::HashSet::new();
    let mut next = config.next_id.max(1);
    for task in &config.tasks {
        if task.id > MAX_TASK_ID || (task.id != 0 && !used.insert(task.id)) {
            return Err(Error::Invalid(
                "invalid or duplicate TODO task identity".into(),
            ));
        }
        next = next.max(task.id + 1);
    }
    for task in &mut config.tasks {
        if task.id == 0 {
            if next > MAX_TASK_ID {
                return Err(Error::Exhausted);
            }
            task.id = next;
            next += 1;
        }
    }
    if next > MAX_TASK_ID + 1 {
        return Err(Error::Exhausted);
    }
    config.next_id = next;
    Ok(())
}

fn task_node(id: u64, part: u64) -> u64 {
    (1 << 63) | (id << 2) | part
}

fn parse(config: &PanelConfig) -> Result<TodoConfig> {
    if config.version != 1 {
        return Err(Error::Invalid("unsupported TODO config version".into()));
    }
    if config.bytes.len() > MAX_CONFIG_BYTES {
        return Err(Error::Invalid(
            "TODO list exceeds configuration size limit".into(),
        ));
    }
    let mut parsed: TodoConfig =
        serde_json::from_slice(&config.bytes).map_err(|e| Error::Invalid(e.to_string()))?;
    if parsed.tasks.len() > MAX_TASKS
        || parsed.tasks.iter().any(|task| {
            task.title.trim().is_empty() || task.title.chars().count() > MAX_TITLE_CHARS
        })
    {
        return Err(Error::Invalid(
            "TODO list exceeds task or title limits".into(),
        ));
    }
    normalize_ids(&mut parsed)?;
    Ok(parsed)
}

pub struct TodoPlugin;

impl PanelProvider for TodoPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        crate::widget_descriptor(TODO_PROVIDER, "待办清单", true)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        parse(config).map(|_| ())
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        Ok(Box::new(TodoWidget {
            theme: crate::read_theme(&ctx),
            ctx,
            key: input.key,
            mount: None,
            config: parse(&input.config)?,
            undo: None,
            motion: None,
            page: 0,
            frame_revision: 0,
            layout_tracker: design::LayoutTracker::default(),
            layout_revision: 0,
            stopped: false,
            fields: None,
        }))
    }
}

struct TodoWidget {
    ctx: PluginContext,
    key: InstanceKey,
    mount: Option<MountKey>,
    config: TodoConfig,
    undo: Option<TodoConfig>,
    motion: Option<ListMotion>,
    page: usize,
    theme: Option<Arc<ThemeSnapshot>>,
    frame_revision: u64,
    layout_tracker: design::LayoutTracker,
    layout_revision: u64,
    stopped: bool,
    /// Geometry of the last frame, so text fields open on the row they edit.
    fields: Option<FieldLayout>,
}

/// What a todo text field needs from the last laid-out frame.
#[derive(Clone, Copy)]
struct FieldLayout {
    scale: design::ContentScale,
    viewport: RectDip,
    colors: Colors,
    chinese: bool,
    page: usize,
    capacity: usize,
}

/// Field a todo editor opens: one task's row, or a new row for an added task.
#[derive(Clone, Copy)]
enum Field {
    Edit(usize),
    Add,
}

/// A task row's card in logical DIPs (`build_todo` lays rows out the same way).
fn row_rect(v: RectDip, slot: usize) -> RectDip {
    RectDip {
        x: v.x + design::CONTENT_INSET,
        y: v.y + LIST_TOP + slot as f32 * ROW_PITCH,
        w: (v.w - design::CONTENT_INSET * 2.0).max(1.0),
        h: ROW_HEIGHT,
    }
}

/// Editing happens in place: the field covers the task's row card with the text where
/// the title is drawn; a new task gets the next empty row on the page (or the first
/// row when the page is full) with a placeholder.
fn field_style(config: &TodoConfig, layout: FieldLayout, field: Field) -> Option<TextInputStyle> {
    let v = layout.viewport;
    let colors = layout.colors;
    let hint = if layout.chinese {
        "新任务…"
    } else {
        "New task…"
    };
    if v.h < CAPSULE_HEIGHT {
        let pill = RectDip {
            x: v.x + 8.0,
            y: v.y + 6.0,
            w: (v.w - 16.0).max(1.0),
            h: (v.h - 12.0).max(1.0),
        };
        return Some(super::input_field(
            layout.scale,
            pill,
            [12.0, 0.0, 12.0, 2.0],
            colors,
            colors.subtle,
            TextInputFont::Body,
            design::CARD_RADIUS,
            matches!(field, Field::Add).then_some(hint),
        ));
    }
    let start = layout.page.saturating_mul(layout.capacity);
    let shown = config
        .tasks
        .len()
        .saturating_sub(start)
        .min(layout.capacity);
    let page = colors.input_surface();
    match field {
        // Editing keeps the row and its checkbox: the box starts just after the
        // checkbox and its text lands exactly on the title.
        Field::Edit(index) => {
            let position = display_order(config)
                .iter()
                .position(|(i, _)| *i == index)?;
            let slot = position
                .checked_sub(start)
                .filter(|s| *s < layout.capacity)?;
            let row = row_rect(v, slot);
            Some(super::input_field(
                layout.scale,
                RectDip {
                    x: row.x + 36.0,
                    y: row.y + 4.0,
                    w: (row.w - 40.0).max(1.0),
                    h: (row.h - 8.0).max(1.0),
                },
                [4.0, 0.0, 6.0, 2.0],
                colors,
                page,
                TextInputFont::Body,
                design::CONTROL_RADIUS,
                None,
            ))
        }
        // A new task is a new, blank row: the next empty one on the page, or the
        // first row when the page is full.
        Field::Add => Some(super::input_field(
            layout.scale,
            row_rect(v, if shown < layout.capacity { shown } else { 0 }),
            [40.0, 0.0, 8.0, 2.0],
            colors,
            page,
            TextInputFont::Body,
            design::CARD_RADIUS,
            Some(hint),
        )),
    }
}

impl TodoWidget {
    fn field_style(&self, field: Field) -> Option<TextInputStyle> {
        field_style(&self.config, self.fields?, field)
    }

    fn redraw(&mut self) -> PanelUpdate {
        self.layout_revision = self.layout_revision.saturating_add(1);
        PanelUpdate {
            commands: vec![HostCommand::Invalidate],
            relayout: false,
        }
    }

    fn change(&mut self, next: TodoConfig) -> Result<PanelUpdate> {
        self.change_with(next, Emphasis::None)
    }

    /// Apply a list change and, unless animation effects are off, let the rows glide
    /// from where they were (FLIP) while the progress bar eases to its new value.
    fn change_with(&mut self, next: TodoConfig, emphasis: Emphasis) -> Result<PanelUpdate> {
        let from_slots = display_order(&self.config)
            .iter()
            .enumerate()
            .map(|(slot, (_, task))| (task.id, slot as f32))
            .collect();
        let from_ratio = done_ratio(&self.config);
        let Some(bytes) = apply_change(&mut self.config, &mut self.undo, next)? else {
            return Ok(PanelUpdate::default());
        };
        let animations = self.theme.as_ref().is_none_or(|theme| theme.animations);
        self.motion =
            Tween::start(motion::NORMAL, Curve::PointToPoint, animations).map(|tween| ListMotion {
                tween,
                from_slots,
                from_ratio,
                emphasis,
            });
        let mut update = self.redraw();
        update.commands.push(HostCommand::PersistConfig(bytes));
        Ok(update)
    }
}

impl PanelInstance for TodoWidget {
    fn initial_presentation(&self) -> Presentation {
        Presentation::Compact
    }

    fn mount(&mut self, ctx: MountContext) -> Result<()> {
        crate::bind_mount(self.key, &mut self.mount, ctx, "TODO instance")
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
            PanelEvent::Invoke { action: ADD, .. } if self.config.tasks.len() < MAX_TASKS => {
                Ok(PanelUpdate {
                    commands: vec![HostCommand::RequestTextInput {
                        action: ADD,
                        initial: String::new(),
                        multiline: false,
                        style: self.field_style(Field::Add),
                    }],
                    relayout: false,
                })
            }
            PanelEvent::Invoke { action: UNDO, .. } => {
                if let Some(previous) = self.undo.clone() {
                    let update = self.change(previous)?;
                    self.undo = None;
                    Ok(update)
                } else {
                    Ok(PanelUpdate::default())
                }
            }
            PanelEvent::Invoke {
                action: CLEAR_DONE, ..
            } => {
                let mut next = self.config.clone();
                next.tasks.retain(|task| !task.done);
                self.change(next)
            }
            PanelEvent::Invoke {
                action: PREVIOUS_PAGE,
                ..
            } if self.page > 0 => {
                self.page -= 1;
                Ok(self.redraw())
            }
            PanelEvent::Invoke {
                action: NEXT_PAGE, ..
            } => {
                self.page = self.page.saturating_add(1);
                Ok(self.redraw())
            }
            PanelEvent::Invoke { action, .. }
                if (TASK_BASE..TASK_BASE + MAX_TASKS as u64).contains(&action) =>
            {
                let mut next = self.config.clone();
                let mut emphasis = Emphasis::None;
                if let Some(task) = next.tasks.get_mut((action - TASK_BASE) as usize) {
                    task.done = !task.done;
                    emphasis = Emphasis::Toggled(task.id);
                }
                self.change_with(next, emphasis)
            }
            PanelEvent::Invoke { action, .. }
                if (EDIT_BASE..EDIT_BASE + MAX_TASKS as u64).contains(&action) =>
            {
                if let Some(task) = self.config.tasks.get((action - EDIT_BASE) as usize) {
                    Ok(PanelUpdate {
                        commands: vec![HostCommand::RequestTextInput {
                            action,
                            initial: task.title.clone(),
                            multiline: false,
                            style: self.field_style(Field::Edit((action - EDIT_BASE) as usize)),
                        }],
                        relayout: false,
                    })
                } else {
                    Ok(PanelUpdate::default())
                }
            }
            PanelEvent::TextSubmitted { action, text }
                if action == ADD || (EDIT_BASE..EDIT_BASE + MAX_TASKS as u64).contains(&action) =>
            {
                let title = text.trim();
                if title.is_empty() {
                    return Ok(PanelUpdate::default());
                }
                if title.chars().count() > MAX_TITLE_CHARS {
                    return Err(Error::Invalid(
                        "TODO title must contain at most 160 characters".into(),
                    ));
                }
                let mut next = self.config.clone();
                let mut emphasis = Emphasis::None;
                if action == ADD {
                    if next.tasks.len() >= MAX_TASKS {
                        return Err(Error::Invalid(
                            "TODO list is full (128 tasks); clear completed tasks first".into(),
                        ));
                    }
                    if next.next_id > MAX_TASK_ID {
                        return Err(Error::Exhausted);
                    }
                    let id = next.next_id;
                    emphasis = Emphasis::Added(id);
                    next.next_id += 1;
                    next.tasks.push(TodoTask {
                        id,
                        title: title.into(),
                        done: false,
                    });
                } else if let Some(task) = next.tasks.get_mut((action - EDIT_BASE) as usize) {
                    task.title = title.into();
                }
                let changed = next != self.config;
                let update = self.change_with(next, emphasis)?;
                if action == ADD && changed {
                    self.page = usize::MAX; // clamped to the last page by prepare_frame
                }
                Ok(update)
            }
            _ => Ok(PanelUpdate::default()),
        }
    }

    fn prepare_frame(&mut self, input: FrameInput) -> Result<Rc<dyn PreparedFrame>> {
        let mount = self.mount.ok_or(Error::Closed)?;
        self.frame_revision = self.frame_revision.checked_add(1).ok_or(Error::Exhausted)?;
        let capacity = page_capacity(
            design::ContentScale::new(input.viewport, input.text_scale)
                .logical_viewport()
                .h,
        );
        let pages = self.config.tasks.len().max(1).div_ceil(capacity);
        self.page = self.page.min(pages - 1);
        let now = Instant::now();
        if self.motion.as_ref().is_some_and(|m| m.tween.done(now)) {
            self.motion = None;
        }
        let mut frame = WidgetFrame::new(mount, self.frame_revision, self.layout_revision, input);
        let colors = Colors::paper(self.theme.as_deref());
        let chinese = input.locale.starts_with("zh");
        self.fields = Some(FieldLayout {
            scale: frame.scale,
            viewport: frame.viewport,
            colors,
            chinese,
            page: self.page,
            capacity,
        });
        build_todo(
            &mut frame,
            &self.config,
            self.page,
            capacity,
            self.undo.is_some(),
            colors,
            chinese,
            self.motion.as_ref().map(|m| (m, m.tween.progress(now))),
        );
        let frame = frame.finish(&mut self.layout_tracker)?;
        Ok(Rc::new(frame))
    }

    fn unmount(&mut self, key: MountKey) {
        if self.mount == Some(key) {
            self.mount = None;
        }
    }

    fn begin_stop(&mut self, _reason: StopReason) {
        self.stopped = true;
        self.mount = None;
    }

    fn next_wake_after(&self) -> Option<std::time::Duration> {
        (!self.stopped && self.motion.is_some()).then_some(FRAME_INTERVAL)
    }
}

/// Which row a list change is about, for its accent motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emphasis {
    None,
    /// Checkbox pops and the row card fades in or out.
    Toggled(u64),
    /// New row rises into place while fading in.
    Added(u64),
}

struct ListMotion {
    tween: Tween,
    /// Display slot of every task before the change, by task id.
    from_slots: HashMap<u64, f32>,
    from_ratio: f32,
    emphasis: Emphasis,
}

fn done_ratio(config: &TodoConfig) -> f32 {
    let total = config.tasks.len();
    if total == 0 {
        return 0.0;
    }
    config.tasks.iter().filter(|task| task.done).count() as f32 / total as f32
}

// Serialize and validate before changing either the live list or its undo snapshot.
// The host remains responsible for acknowledging durable configuration saves.
fn apply_change(
    config: &mut TodoConfig,
    undo: &mut Option<TodoConfig>,
    mut next: TodoConfig,
) -> Result<Option<Arc<[u8]>>> {
    // Undo restores tasks but must not rewind the identity allocator.
    next.next_id = next.next_id.max(config.next_id);
    normalize_ids(&mut next)?;
    if next == *config {
        return Ok(None);
    }
    let bytes: Arc<[u8]> = serde_json::to_vec(&next)
        .map_err(|e| Error::Backend(e.to_string()))?
        .into();
    parse(&PanelConfig {
        version: 1,
        bytes: bytes.clone(),
    })?;
    *undo = Some(std::mem::replace(config, next));
    Ok(Some(bytes))
}

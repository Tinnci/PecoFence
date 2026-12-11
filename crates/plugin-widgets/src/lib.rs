//! First-party local-time widgets. State, date math and layout stay independent of Win32;
//! the host supplies the timer, theme and Direct2D canvas.

use pecofence_plugin_api::{
    Error, HostCommand, InstanceKey, MountContext, MountKey, PanelUpdate, PluginContext,
    ProviderDescriptor, Result, ThemeSnapshot,
};

mod diagram;
mod frame;
pub mod grid;
pub mod holidays;
mod lunar;
mod note;
mod paper_theme;
mod time;
mod todo;

pub(crate) use frame::*;
pub(crate) use pecofence_plugin_api::paper::srgb;

pub use diagram::{DIAGRAM_PROVIDER, DiagramPlugin, diagram_template};
pub use note::{NOTE_PROVIDER, NotePlugin};
pub use time::{
    CALENDAR_PROVIDER, CLOCK_PROVIDER, CalendarPlugin, ClockFace, ClockPlugin, ClockWeight,
    WidgetConfig,
};
pub use todo::{TODO_PROVIDER, TodoPlugin};

pub(crate) fn widget_descriptor(
    id: &'static str,
    display_name: &'static str,
    auto_edit_on_create: bool,
) -> ProviderDescriptor {
    ProviderDescriptor {
        id,
        display_name,
        api_major: 1,
        config_major: 1,
        required_services: &["theme"],
        grid: crate::grid::span_rules(id),
        auto_edit_on_create,
    }
}

pub(crate) fn bind_mount(
    expected: InstanceKey,
    slot: &mut Option<MountKey>,
    ctx: MountContext,
    kind: &str,
) -> Result<()> {
    if ctx.key.instance != expected {
        return Err(Error::Invalid(format!("mount belongs to another {kind}")));
    }
    *slot = Some(ctx.key);
    Ok(())
}

pub(crate) fn read_theme(ctx: &PluginContext) -> Option<std::sync::Arc<ThemeSnapshot>> {
    ctx.theme.with(|service| service.snapshot()).ok()
}

fn invalidate() -> PanelUpdate {
    PanelUpdate {
        commands: vec![HostCommand::Invalidate],
        relayout: false,
    }
}

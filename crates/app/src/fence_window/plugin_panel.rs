//! Generic bridge between object-safe panel instances and the host composition surface.

mod content;
mod handle;
mod messages;
#[cfg(test)]
mod tests;

pub(super) use content::PluginPanelContent;
pub(crate) use handle::PanelHandle;
pub(super) use messages::{handle_message, invoke_chrome_command};

//! Native WinUI 3 Settings component hosted by the application's Reactor lifetime.
//!
//! The component owns transient editor state only. Application settings, workspace identity,
//! persistence, OS integrations, and use cases remain owned by the host application.

mod component;
mod host;
mod pages;
mod projection;
mod rule_editor;
#[cfg(test)]
mod tests;
mod update;
pub mod view;

pub use component::SettingsComponent;
pub use host::{ComponentInput, SettingsEvent, SettingsHost};
pub use view::{ContentOptions, MonitorChoice, PortalOptions, SettingsView, SnapshotChoice};

use component::{Accepted, Confirmation, Notice, Pending, RequestKind, TextDraft, TextField};
use host::{
    ContainerField, ContentKey, HostShared, MAX_REQUESTS, MAX_SEQUENCE, Message, Page,
    set_selected, tr,
};
use projection::{action_confirmation_text, apply_command, confirmation_label, parse_rgb};

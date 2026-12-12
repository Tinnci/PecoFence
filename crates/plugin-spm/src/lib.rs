//! First-party SPM panel adapter.
//!
//! Business decisions remain daemon-owned. This crate consumes versioned read-model snapshots and
//! turns them into layout, hit-test, semantic, and paint data without depending on Win32.

// Fixture payloads are absent from ordinary builds. Providers reject demo
// configurations before a demo parser can be reached.
macro_rules! demo_fixture {
    ($path:literal) => {{
        #[cfg(any(test, feature = "demo-data"))]
        {
            include_str!($path)
        }
        #[cfg(not(any(test, feature = "demo-data")))]
        {
            ""
        }
    }};
}

pub mod board;
pub mod ci_watch;
pub mod freshness;
pub mod issues;
pub mod navigation;
mod panel_support;
pub mod planning;
mod project_setup;
#[cfg(test)]
pub(crate) mod test_support;

pub(crate) fn validate_demo(enabled: bool) -> pecofence_plugin_api::Result<()> {
    if enabled && !cfg!(any(test, feature = "demo-data")) {
        return Err(pecofence_plugin_api::Error::Invalid(
            "demo data requires the demo-data developer feature".into(),
        ));
    }
    Ok(())
}
pub(crate) mod scene_builder;

use pecofence_plugin_api::*;
use serde::{Deserialize, Serialize};
use spm_contracts::{DeliveryScopeId, Envelope, ProjectId, Request};
use std::sync::Arc;

mod panel;
mod view;

pub use panel::{SpmPanel, SpmPlugin};
pub use project_setup::UnselectedConfig;
pub use view::{
    PanelTokens, PanelView, RecordBinding, RecordPart, SnapshotCursor, ViewNode,
    build_presentation_view, build_view, hit_test, layout_snapshot,
};

pub const PROVIDER_ID: &str = "pecofence.spm";
const ACTION_REFRESH: u64 = 1;
const ACTION_COPY_BRIEFING: u64 = 2;
const ACTION_EXPAND: u64 = 3;
const ACTION_BACK_TO_LIST: u64 = 4;
const ACTION_OPEN_BASE: u64 = 1_000;
const ACTION_SELECT_BASE: u64 = 2_000;
const ROW_LOCAL_BASE: u64 = 1 << 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpmConfig {
    pub project_id: ProjectId,
    pub delivery_scope_id: DeliveryScopeId,
    /// Where "Open" may lead; see [`navigation`].
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub navigation_origins: navigation::NavigationOrigins,
}

pub fn encode_request(request: &Request) -> Result<Arc<[u8]>> {
    request
        .validate()
        .map_err(|error| Error::Invalid(error.to_string()))?;
    serde_json::to_vec(request)
        .map(Arc::from)
        .map_err(|error| Error::Invalid(error.to_string()))
}

pub fn decode_event(bytes: &[u8]) -> Result<Envelope> {
    let envelope: Envelope =
        serde_json::from_slice(bytes).map_err(|error| Error::Invalid(error.to_string()))?;
    envelope
        .validate(spm_contracts::Direction::ServerToClient)
        .map_err(|error| Error::Invalid(error.to_string()))?;
    Ok(envelope)
}

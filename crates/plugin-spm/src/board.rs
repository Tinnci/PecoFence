//! Evidence-backed work board: one SPM board revision as a Kanban workspace,
//! a ranked compact list, a capsule and a detail view with lazy evidence.
//!
//! Projection and business rules stay in the SPM backend; this panel shows the
//! board it receives and keeps view state (selection, filters, scroll) by card
//! identity. With `"source": "demo"` a deterministic in-process backend
//! ([`demo`]) serves the same contract, only when explicitly enabled for development.

pub mod demo;
mod input;
pub mod layout;
pub mod model;
pub mod palette;
mod rpc;
mod scene;
pub mod text;

use crate::{decode_event, encode_request};
use layout::{BoardView, Draft, EvidenceView, Input, Layout, Mode, NavCard, Palette, Target, Zoom};
use model::{DisplayColumn, Filter, Tone};
use pecofence_plugin_api::design::{ContentScale, LayoutTracker};
use pecofence_plugin_api::scene::{NodeStyle, Scene, SceneNode};
use pecofence_plugin_api::*;
use serde::{Deserialize, Serialize};
use spm_contracts::{
    BoardSnapshot, Body, BuildBriefingRequest, CardEvidenceResponse, DaemonSessionId,
    DeliveryScopeId, DetailLevel, Event, GetCardEvidenceRequest, IdempotencyKey, OperationId,
    ProjectId, ProjectQuery, RecordId, RefreshOutcome, RefreshRequest, Request,
    ResolveNavigationRequest, Response, Revision, SourceRef, SubscriptionId, Swimlane, ViewKind,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::{Fitter, HostMeasure, Lang};

pub const PROVIDER_ID: &str = "pecofence.spm.board";
pub const CONFIG_VERSION: u16 = 1;
const ACTION_BASE: u64 = 16;
const ACTION_FIND_TEXT: u64 = 2;
/// Ids of the commands the board publishes in its chrome.
const CHROME_REFRESH: u64 = 1;
const CHROME_COPY: u64 = 2;
const CHROME_RESTART_DEMO: u64 = 3;
/// How long a live board may take before the panel says SPM has not answered.
const LIVE_WAIT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardSource {
    #[default]
    Spm,
    /// Deterministic fixtures; the panel says so in its header.
    Demo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardConfig {
    pub project_id: ProjectId,
    pub delivery_scope_id: DeliveryScopeId,
    #[serde(default)]
    pub source: BoardSource,
    /// Where "Open in …" may lead; see [`crate::navigation`].
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub navigation_origins: crate::navigation::NavigationOrigins,
}

/// Panel configuration for the demo board (version, config).
pub fn demo_config() -> (u16, BoardConfig) {
    (
        CONFIG_VERSION,
        BoardConfig {
            project_id: ProjectId::new("orion").expect("valid demo project id"),
            delivery_scope_id: DeliveryScopeId::new("orion-ir-2026-11")
                .expect("valid demo delivery scope id"),
            source: BoardSource::Demo,
            navigation_origins: Default::default(),
        },
    )
}

pub use crate::project_setup::live_config;

pub struct BoardPlugin;

impl PanelProvider for BoardPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        crate::panel_support::spm_descriptor(PROVIDER_ID, "交付看板", CONFIG_VERSION)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        if config.version != CONFIG_VERSION {
            return Err(Error::Invalid("unsupported board config version".into()));
        }
        if crate::project_setup::unselected(&config.bytes) {
            return Ok(());
        }
        let parsed: BoardConfig = serde_json::from_slice(&config.bytes)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        crate::validate_demo(parsed.source == BoardSource::Demo)?;
        crate::navigation::validate_origins(&parsed.navigation_origins)
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        self.validate(&input.config)?;
        if crate::project_setup::unselected(&input.config.bytes) {
            return Ok(Box::new(crate::project_setup::ProjectSetup::new(
                ctx,
                input.key,
                crate::project_setup::Kind::Board,
            )));
        }
        let config: BoardConfig = serde_json::from_slice(&input.config.bytes)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        Ok(Box::new(BoardPanel::new(
            ctx,
            input.key,
            config,
            Instant::now(),
        )?))
    }
}

enum Backend {
    Host,
    Demo(demo::DemoBackend),
}

#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Refresh,
    Evidence(RecordId, Revision),
    Briefing(Revision),
    Navigate(SourceRef),
    /// SPM resolves a Gerrit or Jenkins source to the one watchlist edit that follows it.
    TrackCi(SourceRef),
}

#[derive(Clone, Debug)]
enum Evidence {
    Loading,
    Failed(String),
    Loaded(CardEvidenceResponse),
}

/// Accepts board revisions in order within a daemon session; a new session
/// starts over, as for project snapshots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoardCursor {
    session: Option<DaemonSessionId>,
    revision: Option<Revision>,
}

impl BoardCursor {
    pub fn accept(&mut self, config: &BoardConfig, board: &BoardSnapshot) -> bool {
        if board.project_id != config.project_id
            || board.delivery_scope_id != config.delivery_scope_id
        {
            return false;
        }
        if self.session != Some(board.daemon_session) {
            self.session = Some(board.daemon_session);
            self.revision = None;
        }
        if self.revision.is_some_and(|r| board.revision <= r) {
            return false;
        }
        self.revision = Some(board.revision);
        true
    }
}

pub struct BoardPanel {
    ctx: PluginContext,
    key: InstanceKey,
    config: BoardConfig,
    /// The monitor's CI snapshot (context from the composition root).
    ci: spm_contracts::CiWatchSnapshot,
    /// First-party events raised by this panel, returned with its next update.
    outbox: Vec<HostCommand>,
    backend: Backend,
    subscription: Token,
    server_subscription: Option<SubscriptionId>,
    started: Instant,
    mount: Option<MountKey>,
    board: Option<BoardSnapshot>,
    cursor: BoardCursor,
    load_error: Option<String>,
    view: BoardView,
    zoom: Zoom,
    evidence_open: bool,
    reveal_after_layout: bool,
    selected: Option<RecordId>,
    detail_open: bool,
    filter: Filter,
    collapsed: Vec<Swimlane>,
    tab: DisplayColumn,
    done_open: bool,
    scroll: f32,
    detail_scroll: f32,
    evidence: HashMap<(RecordId, Revision), Evidence>,
    selected_evidence: Option<String>,
    preview_event: Option<(RecordId, String)>,
    pending: HashMap<Token, Pending>,
    refresh_operation: Option<OperationId>,
    board_since_refresh: bool,
    status: Option<(String, Option<Tone>)>,
    palette: Palette,
    fit_cache: RefCell<HashMap<text::FitKey, (String, u32)>>,
    targets: Vec<Target>,
    last: Layout,
    find_bounds: Option<RectDip>,
    view_revision: u64,
    prepared_view_revision: u64,
    layout_revision: u64,
    layout_tracker: LayoutTracker,
    frame_revision: u64,
    ids: HashMap<String, u64>,
    next_id: u64,
    locale: &'static str,
    stopped: bool,
    /// The header last sent to the host, so an unchanged one is not sent again.
    published_chrome: Option<PanelChrome>,
}

impl BoardPanel {
    pub fn new(
        ctx: PluginContext,
        key: InstanceKey,
        config: BoardConfig,
        now: Instant,
    ) -> Result<Self> {
        let theme = ctx
            .theme
            .with(|theme| theme.snapshot())
            .map(|s| (*s).clone())
            .unwrap_or_else(|_| ThemeSnapshot::dark());
        let mut backend = match config.source {
            BoardSource::Spm => Backend::Host,
            BoardSource::Demo => Backend::Demo(demo::DemoBackend::new()),
        };
        let subscription = match &mut backend {
            Backend::Host => {
                let query = ProjectQuery {
                    project_id: config.project_id.clone(),
                    delivery_scope_id: config.delivery_scope_id.clone(),
                    view: ViewKind::Board,
                    filter: None,
                    detail_level: DetailLevel::Standard,
                    sort: Vec::new(),
                };
                let payload =
                    serde_json::to_vec(&query).map_err(|e| Error::Invalid(e.to_string()))?;
                ctx.ipc.with(|ipc| {
                    ipc.subscribe(
                        &ctx.scope,
                        Query {
                            endpoint: "spm.v2/read-model".into(),
                            payload: Arc::from(payload),
                        },
                    )
                })?
            }
            Backend::Demo(demo) => demo.subscribe(now),
        };
        Ok(Self {
            ctx,
            key,
            config,
            ci: Default::default(),
            outbox: vec![],
            backend,
            subscription,
            server_subscription: None,
            started: now,
            mount: None,
            board: None,
            cursor: BoardCursor::default(),
            load_error: None,
            view: BoardView::default(),
            zoom: Zoom::default(),
            evidence_open: false,
            reveal_after_layout: false,
            selected: None,
            detail_open: false,
            filter: Filter::default(),
            collapsed: Vec::new(),
            tab: DisplayColumn::Develop,
            done_open: false,
            scroll: 0.0,
            detail_scroll: 0.0,
            evidence: HashMap::new(),
            selected_evidence: None,
            preview_event: None,
            pending: HashMap::new(),
            refresh_operation: None,
            board_since_refresh: false,
            status: None,
            palette: Palette::from_theme(&theme),
            fit_cache: RefCell::default(),
            targets: Vec::new(),
            last: Layout::default(),
            find_bounds: None,
            view_revision: 1,
            prepared_view_revision: 0,
            layout_revision: 0,
            layout_tracker: LayoutTracker::default(),
            frame_revision: 0,
            ids: HashMap::new(),
            next_id: 2,
            locale: "en",
            stopped: false,
            published_chrome: None,
        })
    }

    fn lang(&self) -> Lang {
        Lang::for_locale(self.locale)
    }

    pub fn board(&self) -> Option<&BoardSnapshot> {
        self.board.as_ref()
    }

    pub fn selected(&self) -> Option<&RecordId> {
        self.selected.as_ref()
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_ref().map(|(s, _)| s.as_str())
    }

    pub fn filter_mut(&mut self) -> &mut Filter {
        self.changed();
        &mut self.filter
    }

    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    pub fn layout(&self) -> &Layout {
        &self.last
    }

    pub fn layout_revision(&self) -> u64 {
        self.layout_revision
    }

    /// Action id of the first control with this target in the last frame.
    pub fn action_for(&self, target: &Target) -> Option<u64> {
        self.targets
            .iter()
            .position(|t| t == target)
            .map(|i| ACTION_BASE + i as u64)
    }

    fn changed(&mut self) {
        self.view_revision += 1;
    }

    fn redraw(&mut self) -> PanelUpdate {
        self.changed();
        PanelUpdate {
            commands: vec![HostCommand::Invalidate],
            relayout: true,
        }
    }

    fn say(&mut self, text: String, tone: Option<Tone>) {
        self.status = Some((text, tone));
    }
}

impl PanelInstance for BoardPanel {
    fn mount(&mut self, ctx: MountContext) -> Result<()> {
        if ctx.key.instance != self.key {
            return Err(Error::Invalid("mount belongs to another instance".into()));
        }
        self.mount = Some(ctx.key);
        Ok(())
    }

    fn event(&mut self, event: PanelEvent) -> Result<PanelUpdate> {
        self.handle(event, Instant::now())
    }

    fn prepare_frame(&mut self, input: FrameInput) -> Result<Rc<dyn PreparedFrame>> {
        let render = self.ctx.render.clone();
        let measure = move |spec: &TextSpec, width: f32| -> Option<(f32, f32)> {
            render
                .with(|r| r.measure(spec, width))
                .ok()
                .map(|m| (m.width, m.height))
        };
        let host = HostMeasure(&measure);
        let scene = self.prepare(input, &host)?;
        Ok(Rc::new(scene))
    }

    fn unmount(&mut self, key: MountKey) {
        if self.mount == Some(key) {
            self.mount = None;
        }
    }

    fn begin_stop(&mut self, _reason: StopReason) {
        self.stopped = true;
        if matches!(self.backend, Backend::Host) {
            for (operation, _) in self.pending.drain() {
                let _ = self.ctx.ipc.with(|ipc| ipc.cancel(operation));
            }
            let _ = self.ctx.ipc.with(|ipc| ipc.cancel(self.subscription));
        } else if let Backend::Demo(demo) = &mut self.backend {
            for (operation, _) in self.pending.drain() {
                demo.cancel(operation);
            }
        }
    }

    fn next_wake_after(&self) -> Option<Duration> {
        let now = Instant::now();
        match &self.backend {
            Backend::Demo(demo) => demo.next_due(now),
            // One wake when the wait ends, to say that SPM has not answered.
            Backend::Host if self.board.is_none() => {
                LIVE_WAIT.checked_sub(now.duration_since(self.started))
            }
            Backend::Host => None,
        }
    }
}

#[cfg(test)]
mod tests;

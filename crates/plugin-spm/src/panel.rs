//! SPM panel provider and instance lifecycle.

use crate::view::{
    PanelTokens, PanelView, RecordPart, SnapshotCursor, ViewNode,
    build_presentation_view_with_selection, prepare_scene,
};
use crate::{
    ACTION_BACK_TO_LIST, ACTION_COPY_BRIEFING, ACTION_EXPAND, ACTION_OPEN_BASE, ACTION_REFRESH,
    ACTION_SELECT_BASE, PROVIDER_ID, SpmConfig, decode_event, encode_request, navigation,
};
use pecofence_plugin_api::design::{ContentScale, LayoutTracker};
use pecofence_plugin_api::*;
use spm_contracts::{
    Body, BuildBriefingRequest, DetailLevel, Event, IdempotencyKey, ProjectQuery, ProjectSnapshot,
    RecordId, RefreshRequest, Request, ResolveNavigationRequest, Response, Revision, RpcMethod,
    ViewKind,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub struct SpmPlugin;

impl PanelProvider for SpmPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        crate::panel_support::spm_descriptor(PROVIDER_ID, "SPM", 2)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        if config.version != 2 {
            return Err(Error::Invalid(
                "unsupported SPM panel config version".into(),
            ));
        }
        let parsed: SpmConfig = serde_json::from_slice(&config.bytes)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        navigation::validate_origins(&parsed.navigation_origins)
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        self.validate(&input.config)?;
        let config: SpmConfig = serde_json::from_slice(&input.config.bytes)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        let project_query = ProjectQuery {
            project_id: config.project_id.clone(),
            delivery_scope_id: config.delivery_scope_id.clone(),
            view: ViewKind::Summary,
            filter: None,
            detail_level: DetailLevel::Standard,
            sort: Vec::new(),
        };
        let query = Query {
            endpoint: "spm.v2/read-model".into(),
            payload: Arc::from(
                serde_json::to_vec(&project_query)
                    .map_err(|error| Error::Invalid(error.to_string()))?,
            ),
        };
        let subscription = ctx.ipc.with(|ipc| ipc.subscribe(&ctx.scope, query))?;
        let tokens = ctx
            .theme
            .with(|theme| {
                theme
                    .snapshot()
                    .map(|snapshot| PanelTokens::from_snapshot(&snapshot))
            })
            .unwrap_or_else(|_| PanelTokens::dark());
        Ok(Box::new(SpmPanel {
            ctx,
            key: input.key,
            config,
            subscription,
            mount: None,
            snapshot: None,
            snapshot_cursor: SnapshotCursor::for_query(project_query),
            layout_tracker: LayoutTracker::default(),
            scene_identities: SceneIdentities::default(),
            source_revision: 0,
            prepared_source_revision: 0,
            layout_revision: 0,
            frame_revision: 0,
            selected_item: None,
            pending_actions: HashMap::new(),
            action_status: None,
            tokens,
            stopped: false,
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SceneKey {
    Fixed(u8, u64),
    Record(RecordId, RecordPart),
}
#[derive(Default)]
struct SceneIdentities {
    next: u64,
    ids: HashMap<SceneKey, u64>,
}
impl SceneIdentities {
    fn bind(
        &mut self,
        view: &mut PanelView,
        snapshot: Option<&ProjectSnapshot>,
        presentation: Presentation,
    ) -> Result<()> {
        let current: std::collections::HashSet<_> = snapshot
            .into_iter()
            .flat_map(|s| s.preview_items.iter().map(|i| &i.record_id))
            .collect();
        // Retain all current records, including ones outside the viewport. Dropped
        // records release map storage; the allocator never reuses their IDs.
        self.ids.retain(|key, _| match key {
            SceneKey::Fixed(..) => true,
            SceneKey::Record(id, _) => current.contains(id),
        });
        let mode = match presentation {
            Presentation::Workspace => 0,
            Presentation::Compact => 1,
            Presentation::Capsule => 2,
        };
        for node in &mut view.nodes {
            if node.id == 1 {
                continue;
            } // root identity is stable in every presentation
            let key = view.records.get(&node.id).map_or_else(
                || SceneKey::Fixed(mode, node.id),
                |record| SceneKey::Record(record.record_id.clone(), record.part),
            );
            node.id = if let Some(id) = self.ids.get(&key) {
                *id
            } else {
                let id = self.next.max(2);
                self.next = id.checked_add(1).ok_or(Error::Exhausted)?;
                self.ids.insert(key, id);
                id
            };
        }
        view.records.clear(); // layout-local bindings have now been consumed
        Ok(())
    }
}

fn validate_record_ids(snapshot: &ProjectSnapshot) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    if snapshot
        .preview_items
        .iter()
        .any(|item| !ids.insert(&item.record_id))
    {
        return Err(Error::Invalid(
            "duplicate SPM preview record identity".into(),
        ));
    }
    Ok(())
}

pub struct SpmPanel {
    ctx: PluginContext,
    key: InstanceKey,
    config: SpmConfig,
    subscription: Token,
    mount: Option<MountKey>,
    snapshot: Option<ProjectSnapshot>,
    snapshot_cursor: SnapshotCursor,
    layout_tracker: LayoutTracker,
    scene_identities: SceneIdentities,
    source_revision: u64,
    prepared_source_revision: u64,
    layout_revision: u64,
    frame_revision: u64,
    selected_item: Option<RecordId>,
    pending_actions: HashMap<Token, (RpcMethod, Option<Revision>)>,
    action_status: Option<String>,
    tokens: PanelTokens,
    stopped: bool,
}

impl PanelInstance for SpmPanel {
    fn mount(&mut self, ctx: MountContext) -> Result<()> {
        if ctx.key.instance != self.key {
            return Err(Error::Invalid("mount belongs to another instance".into()));
        }
        self.mount = Some(ctx.key);
        Ok(())
    }

    fn event(&mut self, event: PanelEvent) -> Result<PanelUpdate> {
        if self.stopped {
            return Err(Error::Closed);
        }
        match event {
            PanelEvent::Completion { operation, result } => {
                let Some((method, revision)) = self.pending_actions.remove(&operation) else {
                    return Ok(PanelUpdate::default());
                };
                let outcome = result.and_then(|bytes| self.finish_action(method, revision, &bytes));
                self.action_status = Some(match outcome {
                    Ok(message) => message,
                    Err(error) => format!("Action failed: {error}"),
                });
                Ok(PanelUpdate {
                    commands: vec![HostCommand::Invalidate],
                    relayout: false,
                })
            }
            PanelEvent::Snapshot {
                subscription,
                bytes,
            } if subscription == self.subscription => {
                let envelope = decode_event(&bytes)?;
                if let Body::Event(Event::Snapshot(snapshot)) = &envelope.body {
                    validate_record_ids(snapshot)?;
                }
                if !self.snapshot_cursor.accept(&envelope) {
                    return Ok(PanelUpdate::default());
                }
                let Body::Event(Event::Snapshot(snapshot)) = envelope.body else {
                    return Ok(PanelUpdate::default());
                };
                self.source_revision = self
                    .source_revision
                    .checked_add(1)
                    .ok_or(Error::Exhausted)?;
                if self.selected_item.as_ref().is_some_and(|id| {
                    !snapshot
                        .preview_items
                        .iter()
                        .any(|item| &item.record_id == id)
                }) {
                    self.selected_item = None;
                }
                self.snapshot = Some(snapshot);
                Ok(PanelUpdate {
                    commands: vec![HostCommand::Invalidate],
                    relayout: true,
                })
            }
            PanelEvent::ThemeChanged { revision } => {
                // Colours changed but geometry did not: refresh tokens and
                // repaint without advancing the layout revision (keeps any
                // in-progress gesture's hit targets stable).
                if let Ok(snapshot) = self.ctx.theme.with(|theme| theme.snapshot()) {
                    if snapshot.revision == revision {
                        self.tokens = PanelTokens::from_snapshot(&snapshot);
                    }
                }
                Ok(PanelUpdate {
                    commands: vec![HostCommand::Invalidate],
                    relayout: false,
                })
            }
            PanelEvent::Invoke {
                action,
                layout_revision,
            } => {
                if layout_revision != self.layout_revision
                    || self.prepared_source_revision != self.source_revision
                {
                    return Ok(PanelUpdate::default());
                }
                if action == ACTION_REFRESH {
                    self.queue_action(Request::Refresh(RefreshRequest {
                        project_id: self.config.project_id.clone(),
                        delivery_scope_id: self.config.delivery_scope_id.clone(),
                        idempotency_key: IdempotencyKey::new(),
                    }))?;
                } else if action == ACTION_EXPAND {
                    return Ok(PanelUpdate {
                        commands: vec![HostCommand::RequestMode(Presentation::Workspace)],
                        relayout: true,
                    });
                } else if action == ACTION_BACK_TO_LIST {
                    self.selected_item = None;
                    return Ok(PanelUpdate {
                        commands: vec![HostCommand::Invalidate],
                        relayout: true,
                    });
                } else if let Some(index) = action
                    .checked_sub(ACTION_SELECT_BASE)
                    .map(|value| value as usize)
                    && let Some(item) = self
                        .snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.preview_items.get(index))
                {
                    self.selected_item = Some(item.record_id.clone());
                    return Ok(PanelUpdate {
                        commands: vec![HostCommand::Invalidate],
                        relayout: true,
                    });
                } else if action == ACTION_COPY_BRIEFING {
                    if let Some(snapshot) = &self.snapshot {
                        self.queue_action(Request::BuildBriefing(BuildBriefingRequest {
                            project_id: snapshot.project_id.clone(),
                            delivery_scope_id: snapshot.delivery_scope_id.clone(),
                            revision: snapshot.revision,
                            locale: "zh-CN".into(),
                            timezone: snapshot.project_timezone.clone(),
                        }))?;
                    }
                } else if let Some(index) = action
                    .checked_sub(ACTION_OPEN_BASE)
                    .map(|value| value as usize)
                    && let Some(target) = self
                        .snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.preview_items.get(index))
                        .and_then(|item| item.source_refs.first())
                {
                    if let Some(snapshot) = &self.snapshot {
                        self.queue_action(Request::ResolveNavigation(ResolveNavigationRequest {
                            source: target.clone(),
                            revision: snapshot.revision,
                        }))?;
                    }
                }
                Ok(PanelUpdate {
                    commands: vec![HostCommand::Invalidate],
                    relayout: false,
                })
            }
            PanelEvent::SuspendInput => Ok(PanelUpdate::default()),
            _ => Ok(PanelUpdate::default()),
        }
    }

    fn prepare_frame(&mut self, input: FrameInput) -> Result<Rc<dyn PreparedFrame>> {
        let mount_key = self.mount.ok_or(Error::Closed)?;
        self.frame_revision = self.frame_revision.checked_add(1).ok_or(Error::Exhausted)?;
        let visible = input.exposure != Exposure::Hidden && input.active;
        let scale = ContentScale::new(input.viewport, input.text_scale);
        let viewport = scale.logical_viewport();
        let mut view = if visible {
            build_presentation_view_with_selection(
                self.snapshot.as_ref(),
                input.presentation,
                viewport,
                self.selected_item.as_ref().and_then(|id| {
                    self.snapshot
                        .as_ref()?
                        .preview_items
                        .iter()
                        .position(|item| &item.record_id == id)
                }),
                &self.tokens,
                chrono::Utc::now(),
            )
        } else {
            PanelView::default()
        };
        if visible && let Some(status) = &self.action_status {
            view.nodes.push(ViewNode {
                id: u64::MAX - 1,
                role: "status",
                text: status.clone(),
                action: None,
                rect: RectDip {
                    x: viewport.x + 12.0,
                    y: (viewport.y + viewport.h - 24.0).max(viewport.y),
                    w: (viewport.w - 24.0).max(0.0),
                    h: 22.0,
                },
                fill: Some(self.tokens.panel),
                foreground: self.tokens.secondary,
            });
        }
        self.scene_identities
            .bind(&mut view, self.snapshot.as_ref(), input.presentation)?;
        for node in &mut view.nodes {
            node.rect = scale.rect(node.rect);
        }
        let scene = prepare_scene(
            view,
            FrameIdentity {
                mount_key,
                frame_revision: self.frame_revision,
                layout_revision: self.layout_revision,
                theme_epoch: input.theme_epoch,
                device_epoch: input.device_epoch,
            },
            input.viewport,
            scale.factor(),
        )?;
        self.layout_revision = self
            .layout_tracker
            .update(scene.hit_tree(), self.source_revision)?;
        self.prepared_source_revision = self.source_revision;
        Ok(Rc::new(scene.with_layout_revision(self.layout_revision)))
    }

    fn unmount(&mut self, key: MountKey) {
        if self.mount == Some(key) {
            self.mount = None;
        }
    }

    fn begin_stop(&mut self, _reason: StopReason) {
        self.stopped = true;
        for (operation, _) in self.pending_actions.drain() {
            let _ = self.ctx.ipc.with(|ipc| ipc.cancel(operation));
        }
        let _ = self.ctx.ipc.with(|ipc| ipc.cancel(self.subscription));
    }
}

impl SpmPanel {
    fn queue_action(&mut self, request: Request) -> Result<()> {
        let method = request.method();
        if self
            .pending_actions
            .values()
            .any(|(pending, _)| *pending == method)
        {
            self.action_status = Some("Action already pending".into());
            return Ok(());
        }
        let revision = match &request {
            Request::BuildBriefing(request) => Some(request.revision),
            Request::ResolveNavigation(request) => Some(request.revision),
            _ => None,
        };
        let payload = encode_request(&request)?;
        match self.ctx.ipc.with(|ipc| ipc.send(&self.ctx.scope, payload)) {
            Ok(operation) => {
                self.pending_actions.insert(operation, (method, revision));
                self.action_status = Some("Request pending".into());
            }
            Err(error) => self.action_status = Some(format!("Action failed: {error}")),
        }
        Ok(())
    }

    fn finish_action(
        &self,
        method: RpcMethod,
        revision: Option<Revision>,
        bytes: &[u8],
    ) -> Result<String> {
        let envelope = decode_event(bytes)?;
        match (method, envelope.body) {
            (RpcMethod::BuildBriefing, Body::Response(Response::BuildBriefing(response)))
                if revision == Some(response.revision) =>
            {
                self.ctx
                    .clipboard
                    .as_ref()
                    .ok_or_else(|| Error::Backend("clipboard unavailable".into()))?
                    .with(|clipboard| clipboard.write_text(&self.ctx.scope, response.text))?;
                Ok("Briefing copied".into())
            }
            (RpcMethod::Refresh, Body::Response(Response::Refresh(response))) => Ok(match response
                .disposition
            {
                spm_contracts::RefreshDisposition::Accepted => "Refresh accepted; awaiting data",
                spm_contracts::RefreshDisposition::Coalesced => "Refresh coalesced; awaiting data",
            }
            .into()),
            (
                RpcMethod::ResolveNavigation,
                Body::Response(Response::ResolveNavigation(response)),
            ) => {
                match navigation::open(
                    &self.ctx,
                    &self.config.navigation_origins,
                    &response.targets,
                ) {
                    Ok(link) => Ok(format!("Opened in {:?}", link.system)),
                    Err(navigation::OpenError::Host(error)) => Err(error),
                    Err(navigation::OpenError::Link(error)) => Err(Error::Backend(match error {
                        navigation::LinkError::NoTarget => {
                            "the source has no link for this record; no link opened".into()
                        }
                        navigation::LinkError::UnknownOrigin(origin) => {
                            format!("navigation origin {origin} not configured; no link opened")
                        }
                        navigation::LinkError::BadPath => {
                            "the source sent an invalid record path; no link opened".into()
                        }
                    })),
                }
            }
            _ => Err(Error::Invalid(
                "unexpected action response or revision".into(),
            )),
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

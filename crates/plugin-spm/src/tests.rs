use super::*;
use crate::view::{build_capsule_view, build_workspace_view};
use crate::{build_presentation_view, build_view, freshness, hit_test, layout_snapshot};
use spm_contracts::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
struct Calls {
    requests: RefCell<Vec<Request>>,
    copied: RefCell<Vec<String>>,
    cancelled: RefCell<Vec<Token>>,
    opened: Cell<u64>,
    opened_uris: RefCell<Vec<String>>,
}
struct Mock(Rc<Calls>);
impl ScopeLease for Mock {
    fn id(&self) -> ScopeId {
        ScopeId(1)
    }
    fn generation(&self) -> u64 {
        1
    }
    fn is_open(&self) -> bool {
        true
    }
}
impl IpcService for Mock {
    fn subscribe(&self, _: &ScopeHandle, _: Query) -> Result<Token> {
        Ok(Token(1))
    }
    fn send(&self, scope: &ScopeHandle, bytes: Arc<[u8]>) -> Result<Token> {
        scope.check()?;
        let request = serde_json::from_slice(&bytes).map_err(|e| Error::Invalid(e.to_string()))?;
        let mut requests = self.0.requests.borrow_mut();
        requests.push(request);
        Ok(Token(requests.len() as u64 + 1))
    }
    fn cancel(&self, token: Token) -> Result<()> {
        self.0.cancelled.borrow_mut().push(token);
        Ok(())
    }
}
impl ClipboardService for Mock {
    fn write_text(&self, scope: &ScopeHandle, text: String) -> Result<Token> {
        scope.check()?;
        self.0.copied.borrow_mut().push(text);
        Ok(Token(99))
    }
}
impl NavigationService for Mock {
    fn open(&self, _: &ScopeHandle, target: ExternalTarget) -> Result<Token> {
        self.0.opened.set(self.0.opened.get() + 1);
        self.0.opened_uris.borrow_mut().push(target.https_uri);
        Ok(Token(99))
    }
}
impl RenderService for Mock {
    fn measure(&self, _: &TextSpec, _: f32) -> Result<TextMetrics> {
        Err(Error::Revoked)
    }
    fn invalidate(&self, _: MountKey, _: Option<RectDip>) -> Result<()> {
        Err(Error::Revoked)
    }
}
impl ThemeService for Mock {
    fn snapshot(&self) -> Result<Arc<ThemeSnapshot>> {
        Err(Error::Revoked)
    }
}
fn capability<S: ?Sized + 'static>(
    service: Box<S>,
    scope: &ScopeHandle,
    keep: &mut Vec<Rc<dyn std::any::Any>>,
) -> Capability<S> {
    let cell = Rc::new(ServiceCell::new(1, service));
    let capability = Capability::new(&cell, scope.clone());
    keep.push(cell);
    capability
}
fn panel() -> (SpmPanel, Rc<Calls>, Vec<Rc<dyn std::any::Any>>) {
    let calls = Rc::new(Calls::default());
    let lease: Rc<dyn ScopeLease> = Rc::new(Mock(calls.clone()));
    let scope = ScopeHandle::from_lease(&lease);
    let mut keep: Vec<Rc<dyn std::any::Any>> = vec![Rc::new(lease)];
    let ctx = PluginContext {
        scope: scope.clone(),
        render: capability::<dyn RenderService>(Box::new(Mock(calls.clone())), &scope, &mut keep),
        theme: capability::<dyn ThemeService>(Box::new(Mock(calls.clone())), &scope, &mut keep),
        ipc: capability::<dyn IpcService>(Box::new(Mock(calls.clone())), &scope, &mut keep),
        clipboard: Some(capability::<dyn ClipboardService>(
            Box::new(Mock(calls.clone())),
            &scope,
            &mut keep,
        )),
        navigation: Some(capability::<dyn NavigationService>(
            Box::new(Mock(calls.clone())),
            &scope,
            &mut keep,
        )),
    };
    let config = SpmConfig {
        project_id: ProjectId::new("fictional-project").unwrap(),
        delivery_scope_id: DeliveryScopeId::new("fictional-scope").unwrap(),
        navigation_origins: Default::default(),
    };
    (
        SpmPanel {
            ctx,
            key: InstanceKey {
                id: 1,
                activation: 1,
            },
            config,
            subscription: Token(1),
            mount: None,
            snapshot: None,
            snapshot_cursor: SnapshotCursor::default(),
            layout_tracker: LayoutTracker::default(),
            scene_identities: SceneIdentities::default(),
            source_revision: 0,
            prepared_source_revision: 0,
            layout_revision: 0,
            frame_revision: 0,
            selected_item: None,
            pending_actions: HashMap::new(),
            action_status: None,
            tokens: PanelTokens::dark(),
            stopped: false,
        },
        calls,
        keep,
    )
}

fn completion(operation: Token, response: Response) -> PanelEvent {
    PanelEvent::Completion {
        operation,
        result: Ok(serde_json::to_vec(&Envelope {
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            daemon_session: Some(DaemonSessionId::new()),
            request_id: Some(RequestId::new()),
            subscription_id: None,
            revision: None,
            body: Body::Response(response),
        })
        .unwrap()
        .into()),
    }
}
fn briefing(revision: u64) -> Response {
    Response::BuildBriefing(BuildBriefingResponse {
        briefing_id: BriefingId::new(),
        revision: Revision(revision),
        text: "Fictional briefing".into(),
        html: None,
        evidence_markers: vec![],
    })
}
fn request_briefing(panel: &mut SpmPanel) {
    panel
        .queue_action(Request::BuildBriefing(BuildBriefingRequest {
            project_id: panel.config.project_id.clone(),
            delivery_scope_id: panel.config.delivery_scope_id.clone(),
            revision: Revision(4),
            locale: "en".into(),
            timezone: "Etc/UTC".into(),
        }))
        .unwrap();
}

#[test]
fn briefing_is_copied_only_after_its_matching_result_and_never_twice() {
    let (mut panel, calls, _keep) = panel();
    request_briefing(&mut panel);
    request_briefing(&mut panel);
    assert_eq!(calls.requests.borrow().len(), 1);
    assert!(calls.copied.borrow().is_empty());
    panel.event(completion(Token(99), briefing(4))).unwrap();
    assert!(calls.copied.borrow().is_empty());
    panel.event(completion(Token(2), briefing(4))).unwrap();
    panel.event(completion(Token(2), briefing(4))).unwrap();
    assert_eq!(&*calls.copied.borrow(), &["Fictional briefing"]);
    assert_eq!(panel.action_status.as_deref(), Some("Briefing copied"));
}

#[test]
fn wrong_briefing_revision_never_writes_the_clipboard() {
    let (mut panel, calls, _keep) = panel();
    request_briefing(&mut panel);
    panel.event(completion(Token(2), briefing(3))).unwrap();
    assert!(calls.copied.borrow().is_empty());
    assert!(
        panel
            .action_status
            .unwrap()
            .contains("unexpected action response or revision")
    );
}

#[test]
fn refresh_acceptance_is_not_reported_as_completed_data_and_stop_revokes_work() {
    let (mut panel, calls, _keep) = panel();
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_REFRESH,
            layout_revision: 0,
        })
        .unwrap();
    panel
        .event(completion(
            Token(2),
            Response::Refresh(RefreshResponse {
                operation_id: OperationId::new(),
                disposition: RefreshDisposition::Accepted,
            }),
        ))
        .unwrap();
    assert_eq!(
        panel.action_status.as_deref(),
        Some("Refresh accepted; awaiting data")
    );
    assert!(panel.snapshot.is_none());
    request_briefing(&mut panel);
    panel.begin_stop(StopReason::Shutdown);
    assert!(calls.cancelled.borrow().contains(&Token(3)));
    assert!(calls.cancelled.borrow().contains(&Token(1)));
    assert_eq!(
        panel.event(completion(Token(3), briefing(4))).unwrap_err(),
        Error::Closed
    );
    assert!(calls.copied.borrow().is_empty());
}

#[test]
fn navigation_resolution_never_opens_an_unconfigured_origin() {
    let (mut panel, calls, _keep) = panel();
    panel
        .pending_actions
        .insert(Token(2), (RpcMethod::ResolveNavigation, Some(Revision(4))));
    panel
        .event(completion(
            Token(2),
            Response::ResolveNavigation(ResolveNavigationResponse {
                targets: vec![NavigationTarget {
                    system: SourceSystem::Jira,
                    configured_origin_id: "fictional-origin".into(),
                    relative_record_path: "//unapproved.example/record".into(),
                }],
            }),
        ))
        .unwrap();
    assert_eq!(calls.opened.get(), 0);
    assert!(panel.action_status.unwrap().contains("no link opened"));
}

#[test]
fn navigation_opens_only_through_a_configured_origin() {
    let (mut panel, calls, _keep) = panel();
    panel.config.navigation_origins = [(
        "meegle-acme".to_owned(),
        "https://meegle.example.com".to_owned(),
    )]
    .into();
    let resolve = |panel: &mut SpmPanel, path: &str| {
        panel
            .pending_actions
            .insert(Token(2), (RpcMethod::ResolveNavigation, Some(Revision(4))));
        panel
            .event(completion(
                Token(2),
                Response::ResolveNavigation(ResolveNavigationResponse {
                    targets: vec![NavigationTarget {
                        system: SourceSystem::Meegle,
                        configured_origin_id: "meegle-acme".into(),
                        relative_record_path: path.into(),
                    }],
                }),
            ))
            .unwrap();
    };
    resolve(&mut panel, "/orion/story/88232");
    assert_eq!(
        *calls.opened_uris.borrow(),
        ["https://meegle.example.com/orion/story/88232"]
    );
    assert_eq!(panel.action_status.as_deref(), Some("Opened in Meegle"));

    resolve(&mut panel, "//evil.example/x");
    assert_eq!(calls.opened.get(), 1);
    assert!(panel.action_status.unwrap().contains("invalid record path"));
}

#[test]
fn config_with_an_unsafe_navigation_origin_is_rejected() {
    let config = |base: &str| PanelConfig {
        version: 2,
        bytes: serde_json::to_vec(&SpmConfig {
            project_id: ProjectId::new("p").unwrap(),
            delivery_scope_id: DeliveryScopeId::new("s").unwrap(),
            navigation_origins: [("meegle-acme".into(), base.into())].into_iter().collect(),
        })
        .unwrap()
        .into(),
    };
    assert!(
        SpmPlugin
            .validate(&config("https://meegle.example.com"))
            .is_ok()
    );
    assert!(
        SpmPlugin
            .validate(&config("http://meegle.example.com"))
            .is_err()
    );
}

fn snapshot(session: DaemonSessionId, revision: u64) -> ProjectSnapshot {
    ProjectSnapshot {
        project_id: ProjectId::new("project-atlas").unwrap(),
        delivery_scope_id: DeliveryScopeId::new("scope-eu").unwrap(),
        baseline_id: Some(BaselineId::new("build-7").unwrap()),
        policy_revision: 1,
        daemon_session: session,
        revision: Revision(revision),
        computed_at: "2026-09-21T01:20:00Z".parse().unwrap(),
        project_timezone: "Asia/Shanghai".into(),
        freshness_ttl_secs: 300,
        sources: vec![],
        overall_gate: OverallGate {
            state: GateStatus::Unsatisfied,
            unsatisfied_count: 2,
            unknown_count: 1,
            applicable_count: 3,
        },
        gates: vec![],
        next_milestone: Some(MilestoneSummary {
            id: "tr5".into(),
            name: "TR5".into(),
            due_at: None,
        }),
        work_summary: WorkSummary {
            total: 1,
            severe_open: 5,
            pending_verification: 11,
        },
        preview_items: vec![WorkItem {
            record_id: RecordId::new("C-104").unwrap(),
            kind: WorkItemKind::Obligation,
            title: "确认验收".into(),
            owner: Some("Owner".into()),
            due_at: None,
            next_step: Some("确认结果".into()),
            source_refs: vec![SourceRef {
                system: SourceSystem::Jira,
                tenant: "main".into(),
                project: "ATLAS".into(),
                record_kind: "issue".into(),
                record_id: "C-104".into(),
            }],
            relation_state: RelationState::Confirmed,
        }],
        customer_obligations: CustomerObligationSummary {
            total: 3,
            accepted: 0,
            pending: 3,
        },
        verification: VerificationSummary::default(),
        merge: MergeSummary::default(),
        trend: TrendSummary {
            basis: TrendBasis::LiveScope,
            points: vec![],
            has_plan_line: false,
        },
    }
}

fn envelope(snapshot: ProjectSnapshot) -> Envelope {
    Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: Some(snapshot.daemon_session),
        request_id: None,
        subscription_id: Some(SubscriptionId::new()),
        revision: Some(snapshot.revision),
        body: Body::Event(Event::Snapshot(snapshot)),
    }
}

#[test]
fn layout_and_hit_testing_are_pure_and_revision_bound() {
    let viewport = RectDip {
        x: 0.0,
        y: 0.0,
        w: 1120.0,
        h: 760.0,
    };
    let data = snapshot(DaemonSessionId::new(), 1);
    let a = build_view(Some(&data), viewport, &PanelTokens::dark());
    let b = build_view(Some(&data), viewport, &PanelTokens::dark());
    assert_eq!(a, b);
    let layout = layout_snapshot(&a, 4);
    assert_eq!(hit_test(&layout, 1020.0, 176.0), Some(ACTION_REFRESH));
    assert!(layout.semantics.iter().any(|node| node.role == "listitem"));
}

#[test]
fn snapshot_revision_is_monotone_and_resets_for_a_new_daemon_session() {
    let session = DaemonSessionId::new();
    let query = ProjectQuery {
        project_id: ProjectId::new("project-atlas").unwrap(),
        delivery_scope_id: DeliveryScopeId::new("scope-eu").unwrap(),
        view: ViewKind::Summary,
        filter: None,
        detail_level: DetailLevel::Standard,
        sort: vec![],
    };
    let mut cursor = SnapshotCursor::for_query(query);
    let current = envelope(snapshot(session, 1));
    assert!(cursor.accept(&current));
    assert!(!cursor.accept(&current));
    assert!(!cursor.accept(&envelope(snapshot(session, 0))));
    let restarted = DaemonSessionId::new();
    assert!(cursor.accept(&envelope(snapshot(restarted, 1))));
    assert!(!cursor.accept(&envelope(snapshot(restarted, 1))));
}

#[test]
fn compact_contains_only_three_items_and_an_expand_action() {
    let mut data = snapshot(DaemonSessionId::new(), 1);
    let template = data.preview_items[0].clone();
    data.preview_items = (0..5)
        .map(|index| {
            let mut item = template.clone();
            item.title = format!("事项 {index}");
            item
        })
        .collect();
    let view = build_presentation_view(
        Some(&data),
        Presentation::Compact,
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 480.0,
            h: 320.0,
        },
        &PanelTokens::dark(),
    );
    assert_eq!(
        view.nodes
            .iter()
            .filter(|node| node.role == "listitem")
            .count(),
        3
    );
    assert!(
        view.nodes
            .iter()
            .any(|node| node.action == Some(ACTION_EXPAND))
    );
    assert!(!view.nodes.iter().any(|node| node.role == "complementary"));
}

#[test]
fn capsule_prioritizes_unknown_count_and_has_no_body_nodes() {
    let data = snapshot(DaemonSessionId::new(), 1);
    let view = build_presentation_view(
        Some(&data),
        Presentation::Capsule,
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 360.0,
            h: 48.0,
        },
        &PanelTokens::dark(),
    );
    assert!(view.nodes.iter().any(|node| node.text.contains("未知 1")));
    assert!(!view.nodes.iter().any(|node| node.role == "listitem"));
    assert_eq!(
        view.nodes
            .iter()
            .filter(|node| node.action.is_some())
            .count(),
        1
    );
}

#[test]
fn workspace_breakpoints_change_metrics_and_detail_layout() {
    let data = snapshot(DaemonSessionId::new(), 1);
    let wide = build_workspace_view(
        Some(&data),
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 1120.0,
            h: 760.0,
        },
        Some(0),
        &PanelTokens::dark(),
        data.computed_at,
    );
    assert!(wide.nodes.iter().any(|node| node.role == "complementary"));
    let narrow = build_workspace_view(
        Some(&data),
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 600.0,
            h: 520.0,
        },
        Some(0),
        &PanelTokens::dark(),
        data.computed_at,
    );
    assert!(narrow.nodes.iter().any(|node| node.role == "article"));
    assert!(!narrow.nodes.iter().any(|node| node.role == "listitem"));
    let metric_rows: Vec<f32> = narrow
        .nodes
        .iter()
        .filter(|node| node.role == "group")
        .map(|node| node.rect.y)
        .collect();
    assert_eq!(metric_rows, vec![88.0, 88.0, 164.0, 164.0]);
}

#[test]
fn data_age_and_degraded_sources_are_shown_without_hiding_gate_counts() {
    let data = snapshot(DaemonSessionId::new(), 1);
    let viewport = RectDip {
        x: 0.0,
        y: 0.0,
        w: 1120.0,
        h: 760.0,
    };
    let tokens = PanelTokens::dark();
    let status = |view: &PanelView| {
        view.nodes
            .iter()
            .find(|node| node.id == 30)
            .map(|node| (node.text.clone(), node.foreground))
            .unwrap()
    };
    // Fresh: wording and colour stay as before.
    let fresh = build_workspace_view(Some(&data), viewport, None, &tokens, data.computed_at);
    let (text, colour) = status(&fresh);
    assert!(
        text.starts_with("数据时间 ") && !text.contains("来源异常"),
        "{text}"
    );
    assert_eq!(colour, tokens.secondary);
    // Older than the TTL: a frozen (or historical) board says so, in the warning colour.
    let later =
        data.computed_at + chrono::Duration::seconds(i64::from(data.freshness_ttl_secs) + 3 * 3600);
    let (text, colour) = status(&build_workspace_view(
        Some(&data),
        viewport,
        None,
        &tokens,
        later,
    ));
    assert!(text.starts_with("数据已过期：3 小时前更新"), "{text}");
    assert_eq!(colour, tokens.warning);
    // A failing source is named even while the snapshot itself is fresh.
    let mut degraded = data.clone();
    degraded.sources = vec![spm_contracts::SourceEvidence {
        source: spm_contracts::SourceSystem::Jenkins,
        tenant: "ci".into(),
        observed_at: degraded.computed_at,
        source_revision: None,
        watermark: None,
        coverage: spm_contracts::CoverageState::Complete,
        page_complete: true,
        permission_complete: true,
        freshness_ttl_secs: 300,
        error: Some(spm_contracts::SourceErrorCode::Unavailable),
    }];
    let assessed = freshness::assess(&degraded, degraded.computed_at);
    assert!(!assessed.stale);
    assert_eq!(
        assessed.degraded,
        vec![spm_contracts::SourceSystem::Jenkins]
    );
    let (text, colour) = status(&build_workspace_view(
        Some(&degraded),
        viewport,
        None,
        &tokens,
        degraded.computed_at,
    ));
    assert!(text.ends_with(" · 来源异常：Jenkins"), "{text}");
    assert_eq!(colour, tokens.warning);
    // A healthy source whose own observation outlived its TTL also counts.
    degraded.sources[0].error = None;
    let source_late = degraded.computed_at + chrono::Duration::seconds(301);
    degraded.computed_at = source_late;
    assert_eq!(
        freshness::assess(&degraded, source_late).degraded,
        vec![spm_contracts::SourceSystem::Jenkins]
    );
    // The capsule keeps its counts and adds a marker only when attention is needed.
    let capsule = |now| {
        build_capsule_view(
            Some(&data),
            RectDip {
                x: 0.0,
                y: 0.0,
                w: 360.0,
                h: 48.0,
            },
            &tokens,
            now,
        )
        .nodes
        .into_iter()
        .find(|node| node.id == 12)
        .unwrap()
        .text
    };
    assert!(!capsule(data.computed_at).starts_with('⚠'));
    let stale = capsule(later);
    assert!(stale.starts_with("⚠ ") && stale.contains(" · "), "{stale}");
    // Clock skew never yields a negative age.
    let skewed = freshness::assess(&data, data.computed_at - chrono::Duration::hours(1));
    assert_eq!((skewed.age_secs, skewed.stale), (0, false));
}

#[test]
fn age_labels_cover_minutes_hours_and_days() {
    assert_eq!(freshness::age_label(5), "不到 1 分钟");
    assert_eq!(freshness::age_label(120), "2 分钟");
    assert_eq!(freshness::age_label(7200), "2 小时");
    assert_eq!(freshness::age_label(3 * 86_400), "3 天");
}

#[test]
fn stale_source_actions_are_rejected_even_when_hit_geometry_is_unchanged() {
    let (mut panel, calls, _keep) = panel();
    panel.mount = Some(MountKey {
        instance: panel.key,
        generation: 1,
    });
    let input = FrameInput {
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: 600.0,
            h: 520.0,
        },
        locale: "en",
        presentation: Presentation::Workspace,
        grouping: Grouping::Single,
        exposure: Exposure::Desktop,
        active: true,
        text_scale: 1.0,
        theme_epoch: 1,
        device_epoch: 1,
    };
    let first = panel.prepare_frame(input).unwrap();
    // An accepted source refresh can replace row identities at identical rectangles.
    panel.source_revision += 1;
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_REFRESH,
            layout_revision: first.identity().layout_revision,
        })
        .unwrap();
    assert!(calls.requests.borrow().is_empty());
    let next = panel.prepare_frame(input).unwrap();
    assert_eq!(first.hit_tree(), next.hit_tree());
    assert!(next.identity().layout_revision > first.identity().layout_revision);
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_REFRESH,
            layout_revision: first.identity().layout_revision,
        })
        .unwrap();
    assert!(calls.requests.borrow().is_empty());
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_REFRESH,
            layout_revision: next.identity().layout_revision,
        })
        .unwrap();
    assert_eq!(calls.requests.borrow().len(), 1);
}

#[test]
fn scaled_prepared_frames_reflow_hits_and_keep_the_host_material_visible() {
    let (mut panel, _calls, _keep) = panel();
    panel.mount = Some(MountKey {
        instance: panel.key,
        generation: 1,
    });
    panel.snapshot = Some(snapshot(DaemonSessionId::new(), 1));
    let mut last_revision = 0;
    for factor in [1.0, 1.25, 1.5, 2.0, 2.25] {
        let viewport = RectDip {
            x: 0.0,
            y: 0.0,
            w: 1120.0,
            h: 760.0,
        };
        let frame = panel
            .prepare_frame(FrameInput {
                viewport,
                locale: "zh-CN",
                presentation: Presentation::Workspace,
                grouping: Grouping::Single,
                exposure: Exposure::Desktop,
                active: true,
                text_scale: factor,
                theme_epoch: 1,
                device_epoch: 1,
            })
            .unwrap();
        assert!(frame.identity().layout_revision > last_revision);
        last_revision = frame.identity().layout_revision;
        for hit in frame.hit_tree() {
            let semantic = frame
                .semantics()
                .iter()
                .find(|node| node.id == hit.id)
                .unwrap();
            assert_eq!(hit.rect, semantic.rect);
        }
        let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
        frame.paint(&mut canvas).unwrap();
        assert!(canvas.is_balanced());
        assert!(!canvas.commands().iter().any(|command| matches!(command,
                pecofence_canvas_test::DrawCommand::FillRoundedRect(rect, _, _) if *rect == viewport)));
        assert!(canvas.commands().iter().any(|command| matches!(command,
                pecofence_canvas_test::DrawCommand::DrawText(_, spec, _) if spec.size_dip == design::TITLE * factor)));
    }
}

#[test]
fn prepared_frame_paints_to_headless_canvas() {
    let data = snapshot(DaemonSessionId::new(), 1);
    let view = build_presentation_view(
        Some(&data),
        Presentation::Capsule,
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 360.0,
            h: 48.0,
        },
        &PanelTokens::dark(),
    );
    let frame = prepare_scene(
        view,
        FrameIdentity {
            mount_key: MountKey {
                instance: InstanceKey {
                    id: 1,
                    activation: 1,
                },
                generation: 1,
            },
            frame_revision: 1,
            layout_revision: 1,
            theme_epoch: 1,
            device_epoch: 1,
        },
        RectDip {
            x: 0.0,
            y: 0.0,
            w: 360.0,
            h: 48.0,
        },
        1.0,
    )
    .unwrap();
    let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
    frame.paint(&mut canvas).unwrap();
    assert!(canvas.is_balanced());
    assert!(!canvas.commands().is_empty());
}

#[test]
fn toolbar_pills_and_buttons_centre_their_labels() {
    let viewport = RectDip {
        x: 0.0,
        y: 0.0,
        w: 360.0,
        h: 48.0,
    };
    let data = snapshot(DaemonSessionId::new(), 1);
    let identity = FrameIdentity {
        mount_key: MountKey {
            instance: InstanceKey {
                id: 1,
                activation: 1,
            },
            generation: 1,
        },
        frame_revision: 1,
        layout_revision: 1,
        theme_epoch: 1,
        device_epoch: 1,
    };
    let view = build_presentation_view(
        Some(&data),
        Presentation::Capsule,
        viewport,
        &PanelTokens::dark(),
    );
    let scene = prepare_scene(view, identity, viewport, 1.0).unwrap();
    let align = |id| {
        let node = scene.nodes().iter().find(|node| node.id == id).unwrap();
        (node.style.align, node.style.text_inset)
    };
    for id in [10, 12, 13] {
        assert_eq!(align(id), (TextAlign::Center, [0.0, 0.0]), "node {id}");
    }
    assert_eq!(align(11).0, TextAlign::MiddleLeading);

    let workspace = RectDip {
        w: 1200.0,
        h: 760.0,
        ..viewport
    };
    let view = build_presentation_view(
        Some(&data),
        Presentation::Workspace,
        workspace,
        &PanelTokens::dark(),
    );
    let scene = prepare_scene(view, identity, workspace, 1.0).unwrap();
    let style = |id| {
        &scene
            .nodes()
            .iter()
            .find(|node| node.id == id)
            .unwrap()
            .style
    };
    assert_eq!(style(31).align, TextAlign::Center);
    assert_eq!(style(30).align, TextAlign::MiddleLeading);
    assert_eq!(style(800).align, TextAlign::TopLeading);
}
fn identity_input(presentation: Presentation, width: f32) -> FrameInput {
    FrameInput {
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: width,
            h: 760.0,
        },
        locale: "en",
        presentation,
        grouping: Grouping::Single,
        exposure: Exposure::Desktop,
        active: true,
        text_scale: 1.0,
        theme_epoch: 1,
        device_epoch: 1,
    }
}

fn accept_snapshot(panel: &mut SpmPanel, snapshot: ProjectSnapshot) -> Result<PanelUpdate> {
    panel.event(PanelEvent::Snapshot {
        subscription: panel.subscription,
        bytes: serde_json::to_vec(&envelope(snapshot)).unwrap().into(),
    })
}

fn mount_identity_panel(panel: &mut SpmPanel) {
    panel.mount = Some(MountKey {
        instance: panel.key,
        generation: 1,
    });
}

fn two_records() -> ProjectSnapshot {
    let mut data = snapshot(DaemonSessionId::new(), 1);
    data.preview_items[0].record_id = RecordId::new("Record-A").unwrap();
    let mut second = data.preview_items[0].clone();
    second.record_id = RecordId::new("Record-B").unwrap();
    second.title = "Second business item".into();
    data.preview_items.push(second);
    data
}

fn record_node(frame: &dyn PreparedFrame, record: &str) -> u64 {
    frame
        .semantics()
        .iter()
        .find(|n| n.role == "listitem" && n.name.starts_with(&format!("{record} ·")))
        .unwrap()
        .id
}

#[test]
fn reordered_snapshot_keeps_selected_record_and_scene_identity_across_modes() {
    let (mut panel, calls, _keep) = panel();
    mount_identity_panel(&mut panel);
    let mut data = two_records();
    accept_snapshot(&mut panel, data.clone()).unwrap();
    let first = panel
        .prepare_frame(identity_input(Presentation::Workspace, 1120.0))
        .unwrap();
    let b = record_node(first.as_ref(), "Record-B");
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_SELECT_BASE + 1,
            layout_revision: first.identity().layout_revision,
        })
        .unwrap();
    assert_eq!(panel.selected_item.as_ref().unwrap().as_str(), "Record-B");
    data.preview_items.swap(0, 1);
    data.revision = Revision(2);
    accept_snapshot(&mut panel, data.clone()).unwrap();
    // The source changed before drawing: an old action cannot run against its new index.
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_OPEN_BASE + 1,
            layout_revision: first.identity().layout_revision,
        })
        .unwrap();
    assert!(calls.requests.borrow().is_empty());
    let reordered = panel
        .prepare_frame(identity_input(Presentation::Workspace, 1120.0))
        .unwrap();
    assert_eq!(record_node(reordered.as_ref(), "Record-B"), b);
    assert!(
        reordered
            .semantics()
            .iter()
            .any(|n| n.role == "complementary" && n.name.contains("Record-B"))
    );
    let detail_id = reordered
        .semantics()
        .iter()
        .find(|n| n.role == "complementary")
        .unwrap()
        .id;
    let mut interaction = design::ControlInteraction {
        focused: Some(b),
        ..Default::default()
    };
    interaction.reconcile(reordered.hit_tree());
    assert_eq!(interaction.focused, Some(b));
    let compact = panel
        .prepare_frame(identity_input(Presentation::Compact, 480.0))
        .unwrap();
    assert_eq!(record_node(compact.as_ref(), "Record-B"), b);
    let narrow = panel
        .prepare_frame(identity_input(Presentation::Workspace, 600.0))
        .unwrap();
    let detail = narrow
        .semantics()
        .iter()
        .find(|n| n.role == "article")
        .unwrap();
    assert_eq!(detail.id, detail_id);
    assert!(detail.name.contains("Record-B"));
    assert_eq!(panel.selected_item.as_ref().unwrap().as_str(), "Record-B");
}

#[test]
fn removed_record_clears_selection_and_its_scene_id_is_never_reassigned() {
    let (mut panel, _, _keep) = panel();
    mount_identity_panel(&mut panel);
    let mut data = two_records();
    accept_snapshot(&mut panel, data.clone()).unwrap();
    let initial = panel
        .prepare_frame(identity_input(Presentation::Workspace, 1120.0))
        .unwrap();
    let b = record_node(initial.as_ref(), "Record-B");
    panel
        .event(PanelEvent::Invoke {
            action: ACTION_SELECT_BASE + 1,
            layout_revision: initial.identity().layout_revision,
        })
        .unwrap();
    let removed = data.preview_items.pop().unwrap();
    data.revision = Revision(2);
    accept_snapshot(&mut panel, data.clone()).unwrap();
    assert!(panel.selected_item.is_none());
    let after = panel
        .prepare_frame(identity_input(Presentation::Workspace, 1120.0))
        .unwrap();
    assert!(!after.semantics().iter().any(|n| n.id == b));
    assert!(
        !panel
            .scene_identities
            .ids
            .keys()
            .any(|k| matches!(k, SceneKey::Record(id, _) if id == &removed.record_id))
    );
    data.preview_items.push(removed);
    data.revision = Revision(3);
    accept_snapshot(&mut panel, data).unwrap();
    let restored = panel
        .prepare_frame(identity_input(Presentation::Workspace, 1120.0))
        .unwrap();
    assert_ne!(record_node(restored.as_ref(), "Record-B"), b);
}

#[test]
fn duplicate_business_ids_are_rejected_before_advancing_the_source_cursor() {
    let (mut panel, _, _keep) = panel();
    mount_identity_panel(&mut panel);
    let data = two_records();
    accept_snapshot(&mut panel, data.clone()).unwrap();
    let revision = panel.source_revision;
    let mut invalid = data.clone();
    invalid.revision = Revision(2);
    invalid.preview_items[1].record_id = invalid.preview_items[0].record_id.clone();
    assert!(accept_snapshot(&mut panel, invalid).is_err());
    assert_eq!(panel.source_revision, revision);
    assert_eq!(panel.snapshot.as_ref().unwrap(), &data);
    let mut valid = data;
    valid.revision = Revision(2);
    assert!(accept_snapshot(&mut panel, valid).unwrap().relayout);
}

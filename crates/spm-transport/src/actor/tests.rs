use super::*;
use tokio::io::AsyncReadExt;

#[test]
fn connection_failure_reports_changes_summarizes_outages_and_resets_after_recovery() {
    let now = Instant::now();
    let mut log = ConnectFailureLog::default();
    assert_eq!(
        log.record("missing pipe".into(), now),
        Some(ConnectFailureReport {
            suppressed: 0,
            is_new: true,
        })
    );
    for seconds in 1..300 {
        assert_eq!(
            log.record("missing pipe".into(), now + Duration::from_secs(seconds)),
            None
        );
    }
    assert_eq!(
        log.record("missing pipe".into(), now + Duration::from_secs(300)),
        Some(ConnectFailureReport {
            suppressed: 299,
            is_new: false,
        })
    );
    assert_eq!(
        log.record("access denied".into(), now + Duration::from_secs(301)),
        Some(ConnectFailureReport {
            suppressed: 0,
            is_new: true,
        })
    );
    assert_eq!(
        log.record("access denied".into(), now + Duration::from_secs(302)),
        None
    );
    assert_eq!(
        log.record("missing pipe".into(), now + Duration::from_secs(303)),
        Some(ConnectFailureReport {
            suppressed: 1,
            is_new: true,
        })
    );
    log = ConnectFailureLog::default();
    assert_eq!(
        log.record("missing pipe".into(), now + Duration::from_secs(304)),
        Some(ConnectFailureReport {
            suppressed: 0,
            is_new: true,
        })
    );
}
use spm_contracts::{DeliveryScopeId, DetailLevel, ProjectId, SubscribeResponse, ViewKind};

fn query() -> ProjectQuery {
    ProjectQuery {
        project_id: ProjectId::new("project").unwrap(),
        delivery_scope_id: DeliveryScopeId::new("scope").unwrap(),
        view: ViewKind::Summary,
        filter: None,
        detail_level: DetailLevel::Standard,
        sort: Vec::new(),
    }
}

fn route() -> Route {
    Route {
        owner: ScopeId(1),
        generation: 1,
    }
}

fn subscribe(local: Token) -> Command {
    Command::Subscribe {
        local,
        route: route(),
        query: query(),
    }
}

fn actor() -> Actor {
    let (_, receivers) = channel();
    Actor {
        endpoint: String::new(),
        receivers,
        connection_state: Arc::new(AtomicU8::new(0)),
        sink: Arc::new(PipeState::new(|| {})),
        active: HashMap::new(),
        local_queries: HashMap::new(),
        cancelled_tokens: HashSet::new(),
        remote_queries: HashMap::new(),
        pending_subscribes: HashMap::new(),
        pending_operations: HashMap::new(),
        daemon_session: None,
        peer_minor: PROTOCOL_MINOR,
    }
}

fn action(actor: &mut Actor, token: Token, method: RpcMethod) -> RequestId {
    actor
        .sink
        .test_operation(token, route().owner, route().generation);
    let id = RequestId::new();
    let sent_at = Instant::now();
    actor.pending_operations.insert(
        id,
        PendingOperation {
            local: token,
            route: route(),
            method,
            sent_at,
            deadline: sent_at + OPERATION_TIMEOUT,
        },
    );
    id
}

fn action_reply(session: DaemonSessionId, id: RequestId) -> Envelope {
    Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: Some(session),
        request_id: Some(id),
        subscription_id: None,
        revision: None,
        body: Body::Response(Response::Refresh(spm_contracts::RefreshResponse {
            operation_id: spm_contracts::OperationId::new(),
            disposition: spm_contracts::RefreshDisposition::Accepted,
        })),
    }
}

#[test]
fn action_response_is_correlated_once_and_ignores_foreign_sessions() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    actor.daemon_session = Some(session);
    let id = action(&mut actor, Token(10), RpcMethod::Refresh);
    let reply = action_reply(session, id);
    actor.route_incoming(action_reply(DaemonSessionId::new(), id));
    actor.route_incoming(action_reply(session, RequestId::new()));
    assert_eq!(actor.pending_operations.len(), 1);
    assert!(actor.sink.test_events().is_empty());
    actor.route_incoming(reply.clone());
    actor.route_incoming(reply);
    let events = actor.sink.test_events();
    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0],
        pecofence_plugin_api::PanelEvent::Completion {
            operation: Token(10),
            result: Ok(_)
        }
    ));
    assert!(actor.pending_operations.is_empty());
}

#[test]
fn wrong_method_deadline_and_disconnect_terminalize_only_the_owned_call() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    actor.daemon_session = Some(session);
    let wrong = action(&mut actor, Token(10), RpcMethod::BuildBriefing);
    actor.route_incoming(action_reply(session, wrong));
    let expired = action(&mut actor, Token(11), RpcMethod::Refresh);
    actor.pending_operations.get_mut(&expired).unwrap().deadline = Instant::now();
    action(&mut actor, Token(12), RpcMethod::Refresh);
    actor.expire_operations(Instant::now());
    assert_eq!(actor.pending_operations.len(), 1);
    actor.fail_operations("connection lost; remote outcome unknown");
    let events = actor.sink.test_events();
    assert_eq!(events.len(), 3);
    for (event, expected) in events.iter().zip([Token(10), Token(11), Token(12)]) {
        assert!(
            matches!(event, pecofence_plugin_api::PanelEvent::Completion { operation, result: Err(_) } if *operation == expected)
        );
    }
    assert!(actor.pending_operations.is_empty());
}

#[test]
fn cancelled_operations_do_not_receive_late_responses() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    actor.daemon_session = Some(session);
    let id = action(&mut actor, Token(10), RpcMethod::Refresh);
    actor.cancel_operation(Token(10));
    actor.route_incoming(action_reply(session, id));
    assert!(actor.sink.test_events().is_empty());
}

#[tokio::test]
async fn late_ack_does_not_attach_to_a_recreated_subscription() {
    let mut actor = actor();
    actor.daemon_session = Some(DaemonSessionId::new());
    let (mut writer, mut reader) = tokio::io::duplex(4096);
    actor
        .apply_connected(subscribe(Token(1)), &mut writer)
        .await
        .unwrap();
    let first = read_envelope(&mut reader).await.unwrap();
    actor
        .apply_connected(Command::Unsubscribe { local: Token(1) }, &mut writer)
        .await
        .unwrap();
    actor
        .apply_connected(subscribe(Token(2)), &mut writer)
        .await
        .unwrap();
    let second = read_envelope(&mut reader).await.unwrap();
    let session = actor.daemon_session;
    let ack = |request_id, subscription_id| Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: session,
        request_id,
        subscription_id: None,
        revision: None,
        body: Body::Response(Response::Subscribe(SubscribeResponse {
            subscription_id,
            accepted_query: query(),
            initial_revision: spm_contracts::Revision(1),
        })),
    };
    let old_remote = SubscriptionId::new();
    let new_remote = SubscriptionId::new();
    assert_eq!(
        actor.route_incoming(ack(first.request_id, old_remote)),
        Some(old_remote)
    );
    assert!(!actor.remote_queries.contains_key(&old_remote));
    assert_eq!(
        actor.route_incoming(ack(second.request_id, new_remote)),
        None
    );
    assert_eq!(actor.active.get(&query()).unwrap().remote, Some(new_remote));
    assert_eq!(actor.remote_queries.len(), 1);
}

#[tokio::test]
async fn unknown_scope_at_startup_retries_after_first_snapshot_is_committed() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    actor.daemon_session = Some(session);
    let (mut writer, mut reader) = tokio::io::duplex(4096);
    actor
        .apply_connected(subscribe(Token(1)), &mut writer)
        .await
        .unwrap();
    let first = read_envelope(&mut reader).await.unwrap();
    actor.route_incoming(Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: Some(session),
        request_id: first.request_id,
        subscription_id: None,
        revision: None,
        body: Body::Error(spm_contracts::ErrorDto {
            code: spm_contracts::ErrorCode::UnknownScope,
            request_id: first.request_id,
            retryable: false,
            message: "snapshot not committed yet".into(),
            details: None,
        }),
    });
    assert!(actor.pending_subscribes.is_empty());
    actor.retry_unbound(&mut writer).await.unwrap();
    let second = read_envelope(&mut reader).await.unwrap();
    assert_ne!(second.request_id, first.request_id);
    actor.route_incoming(Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: Some(session),
        request_id: second.request_id,
        subscription_id: None,
        revision: None,
        body: Body::Response(Response::Subscribe(SubscribeResponse {
            subscription_id: SubscriptionId::new(),
            accepted_query: query(),
            initial_revision: spm_contracts::Revision(1),
        })),
    });
    assert!(actor.active.get(&query()).unwrap().remote.is_some());
    actor.retry_unbound(&mut writer).await.unwrap();
    assert!(actor.pending_subscribes.is_empty());
}

#[test]
fn late_snapshot_cannot_replace_a_newer_revision() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    let remote = SubscriptionId::new();
    actor.daemon_session = Some(session);
    actor.apply_offline(subscribe(Token(1)));
    actor.remote_queries.insert(remote, query());
    actor.active.get_mut(&query()).unwrap().remote = Some(remote);
    let snapshot: spm_contracts::ProjectSnapshot = serde_json::from_str(include_str!(
        "../../../spm-contracts/fixtures/snapshots/fictional-example.json"
    ))
    .unwrap();
    let envelope = |revision| {
        let mut snapshot = snapshot.clone();
        snapshot.daemon_session = session;
        snapshot.project_id = query().project_id;
        snapshot.delivery_scope_id = query().delivery_scope_id;
        snapshot.revision = spm_contracts::Revision(revision);
        Envelope {
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            daemon_session: Some(session),
            request_id: None,
            subscription_id: Some(remote),
            revision: Some(snapshot.revision),
            body: Body::Event(Event::Snapshot(snapshot)),
        }
    };
    actor.route_incoming(envelope(42));
    let latest = actor.active.get(&query()).unwrap().latest.clone().unwrap();
    actor.route_incoming(envelope(41));
    actor.route_incoming(envelope(42));
    assert_eq!(
        actor.active.get(&query()).unwrap().latest.as_ref(),
        Some(&latest)
    );
    actor.route_incoming(envelope(43));
    let newer: Envelope =
        serde_json::from_slice(actor.active.get(&query()).unwrap().latest.as_ref().unwrap())
            .unwrap();
    assert_eq!(newer.revision, Some(spm_contracts::Revision(43)));
}

fn test_envelope() -> Envelope {
    Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: None,
        request_id: None,
        subscription_id: None,
        revision: None,
        body: Body::Request(Request::Hello(HelloRequest {
            client_build: String::new(),
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            features: BTreeSet::new(),
        })),
    }
}

#[tokio::test]
async fn silent_stream_reaped_within_2s() {
    let (reader, _silent_peer) = tokio::io::duplex(1024);
    let (tx, _rx) = mpsc::channel(32);
    let handle = spawn_reader(reader, tx);
    assert!(
        tokio::time::timeout(
            Duration::from_secs(2),
            reap_reader(handle, Duration::from_secs(2))
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
async fn eof_ends_reader() {
    let (reader, mut peer) = tokio::io::duplex(1024);
    let (tx, mut rx) = mpsc::channel(32);
    let handle = spawn_reader(reader, tx);
    write_envelope(&mut peer, &test_envelope()).await.unwrap();
    drop(peer);
    assert!(rx.recv().await.is_some());
    assert!(
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .is_ok()
    );
}

#[tokio::test]
async fn receiver_dropped_ends_reader() {
    let (reader, mut peer) = tokio::io::duplex(1024);
    let (tx, rx) = mpsc::channel(32);
    let handle = spawn_reader(reader, tx);
    drop(rx);
    write_envelope(&mut peer, &test_envelope()).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .is_ok()
    );
}

#[tokio::test]
async fn reap_finished_reader_is_fast() {
    let (reader, peer) = tokio::io::duplex(1024);
    let (tx, _rx) = mpsc::channel(32);
    let handle = spawn_reader(reader, tx);
    drop(peer);
    while !handle.is_finished() {
        tokio::task::yield_now().await;
    }
    assert!(
        tokio::time::timeout(
            Duration::from_millis(100),
            reap_reader(handle, Duration::from_secs(2))
        )
        .await
        .unwrap()
    );
}

#[test]
fn data_capacity_and_control_bypass() {
    let (handle, mut receivers) = channel();
    for id in 1..=64 {
        assert!(handle.subscribe(Token(id), ScopeId(1), 1, query()).is_ok());
    }
    assert!(handle.subscribe(Token(65), ScopeId(1), 1, query()).is_err());
    assert!(handle.unsubscribe(Token(1)).is_ok());
    assert!(matches!(
        receivers.control.try_recv(),
        Ok(Command::Unsubscribe { local: Token(1) })
    ));
}

#[test]
fn closed_receivers_reject_all_commands() {
    let (handle, receivers) = channel();
    drop(receivers);
    assert!(handle.subscribe(Token(1), ScopeId(1), 1, query()).is_err());
    assert!(handle.unsubscribe(Token(1)).is_err());
    let envelope = Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: None,
        request_id: None,
        subscription_id: None,
        revision: None,
        body: Body::Request(Request::Hello(HelloRequest {
            client_build: String::new(),
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            features: BTreeSet::new(),
        })),
    };
    let Body::Request(request) = envelope.body else {
        unreachable!()
    };
    assert!(handle.request(Token(1), ScopeId(1), 1, request).is_err());
}

#[test]
fn tombstones_resolve_cross_channel_order() {
    let mut actor = actor();
    let local = Token(7);
    actor.apply_offline(Command::Unsubscribe { local });
    assert!(actor.cancelled_tokens.contains(&local));
    actor.apply_offline(subscribe(local));
    assert!(!actor.local_queries.contains_key(&local));
    assert!(actor.active.is_empty());
    assert!(actor.cancelled_tokens.is_empty());

    actor.apply_offline(subscribe(local));
    assert!(actor.local_queries.contains_key(&local));
    assert_eq!(actor.active.len(), 1);
    actor.apply_offline(Command::Unsubscribe { local });
    assert!(actor.local_queries.is_empty());
    assert!(actor.active.is_empty());
    assert!(actor.cancelled_tokens.is_empty());
}

#[test]
fn hundred_subscribe_unsubscribe_cycles_leave_no_residue() {
    let (handle, receivers) = channel();
    let mut actor = actor();
    actor.receivers = receivers;
    for id in 1..=100 {
        let local = Token(id);
        if id % 10 == 0 {
            handle.unsubscribe(local).unwrap();
            let command = actor.receivers.control.try_recv().unwrap();
            actor.apply_offline(command);
            handle.subscribe(local, ScopeId(1), 1, query()).unwrap();
            let command = actor.receivers.data.try_recv().unwrap();
            actor.apply_offline(command);
            assert!(!actor.cancelled_tokens.contains(&local));
        }
        handle.subscribe(local, ScopeId(1), 1, query()).unwrap();
        let command = actor.receivers.data.try_recv().unwrap();
        actor.apply_offline(command);
        handle.unsubscribe(local).unwrap();
        let command = actor.receivers.control.try_recv().unwrap();
        actor.apply_offline(command);
    }
    assert!(actor.local_queries.is_empty());
    assert!(actor.active.is_empty());
    assert!(actor.remote_queries.is_empty());
    assert!(actor.pending_subscribes.is_empty());
    assert!(actor.cancelled_tokens.is_empty());
}

#[test]
fn tombstone_overflow_clears_and_continues() {
    let mut actor = actor();
    for id in 1..=4096 {
        actor.apply_offline(Command::Unsubscribe { local: Token(id) });
    }
    assert_eq!(actor.cancelled_tokens.len(), 4096);
    actor.apply_offline(Command::Unsubscribe { local: Token(4097) });
    assert!(actor.cancelled_tokens.is_empty());
    actor.apply_offline(Command::Unsubscribe { local: Token(4098) });
    actor.apply_offline(subscribe(Token(4098)));
    assert!(actor.local_queries.is_empty());
    actor.apply_offline(subscribe(Token(4099)));
    assert!(actor.local_queries.contains_key(&Token(4099)));
}
#[tokio::test]
async fn minor_zero_peer_rejects_planning_locally_before_writing() {
    let mut actor = actor();
    actor.peer_minor = 0;
    actor.daemon_session = Some(DaemonSessionId::new());
    let local = Token(77);
    actor
        .sink
        .test_operation(local, route().owner, route().generation);
    let request = Request::GetDeliveryPlan(spm_contracts::GetDeliveryPlanRequest {
        project_id: ProjectId::new("DEMO").unwrap(),
        delivery_scope_id: DeliveryScopeId::new("release").unwrap(),
        plan_id: "plan".into(),
        plan_revision: None,
        offset: 0,
        limit: 200,
    });
    let (mut write, mut read) = tokio::io::duplex(4096);
    actor
        .apply_connected(
            Command::Request {
                local,
                route: route(),
                request,
            },
            &mut write,
        )
        .await
        .unwrap();
    assert!(actor.pending_operations.is_empty());
    assert!(matches!(
        actor.sink.test_events().pop(),
        Some(pecofence_plugin_api::PanelEvent::Completion {
            operation: Token(77),
            result: Err(Error::Backend(_))
        })
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(10), read.read_u8())
            .await
            .is_err()
    );
    let envelope = actor
        .request_envelope(
            RequestId::new(),
            Request::GetCapabilities(spm_contracts::GetCapabilitiesRequest {}),
        )
        .unwrap();
    assert_eq!(envelope.protocol_minor, 0);
}
#[test]
fn board_pushes_are_routed_only_to_their_scoped_board_subscription() {
    let mut actor = actor();
    let session = DaemonSessionId::new();
    actor.daemon_session = Some(session);
    let mut q = query();
    q.view = spm_contracts::ViewKind::Board;
    let remote = SubscriptionId::new();
    actor.apply_offline(Command::Subscribe {
        local: Token(9),
        route: route(),
        query: q.clone(),
    });
    actor.remote_queries.insert(remote, q.clone());
    actor.active.get_mut(&q).unwrap().remote = Some(remote);
    let mut board: spm_contracts::BoardSnapshot = serde_json::from_str(include_str!(
        "../../../plugin-spm/fixtures/board-demo/step1-board.json"
    ))
    .unwrap();
    board.project_id = q.project_id.clone();
    board.delivery_scope_id = q.delivery_scope_id.clone();
    board.daemon_session = session;
    let event = |b: spm_contracts::BoardSnapshot| Envelope {
        protocol_major: PROTOCOL_MAJOR,
        protocol_minor: PROTOCOL_MINOR,
        daemon_session: Some(session),
        request_id: None,
        subscription_id: Some(remote),
        revision: Some(b.revision),
        body: Body::Event(Event::Board(b)),
    };
    let mut wrong = board.clone();
    wrong.project_id = ProjectId::new("other-project").unwrap();
    actor.route_incoming(event(wrong));
    assert!(actor.active[&q].latest.is_none());
    actor.route_incoming(event(board));
    assert!(actor.active[&q].latest.is_some());
}

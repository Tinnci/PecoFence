//! Bounded protocol actor; native connection setup is Windows-only.
use super::*;
mod io;
#[cfg(test)]
mod tests;

#[cfg(windows)]
use io::jitter;
#[cfg(windows)]
pub use io::probe;
#[cfg(test)]
use io::read_envelope;
use io::{reap_reader, spawn_reader, write_envelope};
#[cfg(test)]
use pecofence_plugin_api::ScopeId;
use pecofence_plugin_api::{Error, Token};
use pecofence_plugin_kernel::CancellationToken;
use spm_contracts::{
    Body, DaemonSessionId, Direction, Envelope, Event, Feature, HelloRequest, PROTOCOL_MAJOR,
    PROTOCOL_MINOR, ProjectQuery, Request, RequestId, Response, RpcMethod, SubscribeRequest,
    SubscriptionId, UnsubscribeRequest,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

const OPERATION_TIMEOUT: Duration = Duration::from_secs(15);

/// Masks Windows SID segments like `S-1-5-21-...-500` in endpoints written to logs.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn redact_endpoint(endpoint: &str) -> String {
    const PREFIX: &str = "S-1-5-";
    let mut out = String::with_capacity(endpoint.len());
    let mut rest = endpoint;
    while let Some(pos) = rest.find(PREFIX) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + PREFIX.len()..];
        let bytes = after.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        let mut groups = usize::from(idx > 0);
        while idx < bytes.len() && bytes[idx] == b'-' {
            let mut next = idx + 1;
            while next < bytes.len() && bytes[next].is_ascii_digit() {
                next += 1;
            }
            if next == idx + 1 {
                break;
            }
            groups += 1;
            idx = next;
        }
        if groups >= 2 {
            out.push_str("S-1-5-...-REDACTED");
            rest = &after[idx..];
        } else {
            out.push_str(PREFIX);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Keep retrying independently of diagnostics: warn on the first/changed error,
/// then summarize a persistent outage at debug level at most once every five minutes.
#[derive(Debug, PartialEq, Eq)]
struct ConnectFailureReport {
    suppressed: u64,
    is_new: bool,
}

#[derive(Default)]
struct ConnectFailureLog {
    last: Option<(String, Instant)>,
    suppressed: u64,
}

impl ConnectFailureLog {
    fn record(&mut self, error: String, now: Instant) -> Option<ConnectFailureReport> {
        let same_error = self.last.as_ref().is_some_and(|(prev, _)| prev == &error);
        if same_error
            && self
                .last
                .as_ref()
                .is_some_and(|(_, at)| now.duration_since(*at) < Duration::from_secs(300))
        {
            self.suppressed = self.suppressed.saturating_add(1);
            return None;
        }
        self.last = Some((error, now));
        Some(ConnectFailureReport {
            suppressed: std::mem::take(&mut self.suppressed),
            is_new: !same_error,
        })
    }
}

struct PendingOperation {
    local: Token,
    route: Route,
    method: RpcMethod,
    sent_at: Instant,
    deadline: Instant,
}

struct ActiveQuery {
    pending: Option<RequestId>,
    routes: HashMap<Token, Route>,
    remote: Option<SubscriptionId>,
    latest: Option<Arc<[u8]>>,
}

#[cfg_attr(not(windows), allow(dead_code))]
struct Actor {
    endpoint: String,
    receivers: Receivers,
    connection_state: Arc<AtomicU8>,
    sink: Arc<PipeState>,
    active: HashMap<ProjectQuery, ActiveQuery>,
    local_queries: HashMap<Token, ProjectQuery>,
    cancelled_tokens: HashSet<Token>,
    remote_queries: HashMap<SubscriptionId, ProjectQuery>,
    pending_subscribes: HashMap<RequestId, ProjectQuery>,
    pending_operations: HashMap<RequestId, PendingOperation>,
    daemon_session: Option<DaemonSessionId>,
    peer_minor: u16,
}

#[cfg(windows)]
pub async fn run(
    endpoint: String,
    receivers: Receivers,
    handle: TransportHandle,
    sink: Arc<PipeState>,
    cancel: CancellationToken,
) {
    let endpoint_for_log = redact_endpoint(&endpoint);
    let mut actor = Actor {
        endpoint,
        receivers,
        connection_state: handle.state,
        sink,
        active: HashMap::new(),
        local_queries: HashMap::new(),
        cancelled_tokens: HashSet::new(),
        remote_queries: HashMap::new(),
        pending_subscribes: HashMap::new(),
        pending_operations: HashMap::new(),
        daemon_session: None,
        peer_minor: PROTOCOL_MINOR,
    };
    tracing::info!(endpoint = %endpoint_for_log, "transport.run");
    let mut delay = Duration::from_millis(500);
    let mut failures = ConnectFailureLog::default();
    actor.set_state(ConnectionState::Connecting);
    while !cancel.is_cancelled() {
        let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(&actor.endpoint);
        match pipe {
            Ok(pipe) => {
                failures = ConnectFailureLog::default();
                match actor.connected(pipe, &cancel).await {
                    Ok(()) if cancel.is_cancelled() => break,
                    Ok(()) | Err(()) => {
                        actor.sink.record_reconnect();
                        actor.set_state(ConnectionState::Reconnecting);
                        actor.reset_remote();
                    }
                }
                delay = Duration::from_millis(500);
            }
            Err(error) => {
                if let Some(report) = failures.record(error.to_string(), Instant::now()) {
                    if report.is_new {
                        tracing::warn!(%error, suppressed = report.suppressed, endpoint = %endpoint_for_log, "transport.connect_failed");
                    } else {
                        tracing::debug!(%error, suppressed = report.suppressed, endpoint = %endpoint_for_log, "transport.connect_failed");
                    }
                }
                actor.set_state(if actor.daemon_session.is_some() {
                    ConnectionState::Reconnecting
                } else {
                    ConnectionState::Connecting
                });
            }
        }
        let wait = jitter(delay);
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(wait) => {},
            command = actor.receivers.control.recv() => {
                let Some(command) = command else { break };
                actor.apply_offline(command);
            }
            command = actor.receivers.data.recv() => {
                let Some(command) = command else { break };
                actor.apply_offline(command);
            }
        }
        delay = (delay * 2).min(Duration::from_secs(15));
    }
    actor.fail_operations("transport stopped; remote outcome unknown");
    while let Ok(command) = actor.receivers.data.try_recv() {
        actor.apply_offline(command);
    }
    actor.set_state(ConnectionState::Disconnected);
}

impl Actor {
    fn discard_cancelled(&mut self, local: Token) -> bool {
        if self.cancelled_tokens.remove(&local) {
            tracing::debug!(token = local.0, "transport.subscribe_cancelled");
            true
        } else {
            false
        }
    }

    fn unsubscribe_local(&mut self, local: Token) -> Option<SubscriptionId> {
        if self.local_queries.contains_key(&local) {
            self.remove_local(local)
        } else {
            self.cancelled_tokens.insert(local);
            if self.cancelled_tokens.len() > 4096 {
                self.cancelled_tokens.clear();
                tracing::warn!("transport.cancelled_tokens_overflow");
            }
            None
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn set_state(&self, state: ConnectionState) {
        let previous = self.connection_state.swap(state as u8, Ordering::AcqRel);
        if previous != state as u8 {
            tracing::info!(?state, endpoint = %redact_endpoint(&self.endpoint), "transport.connection_state");
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn reset_remote(&mut self) {
        self.fail_operations("connection lost; remote outcome unknown");
        self.remote_queries.clear();
        self.pending_subscribes.clear();
        for active in self.active.values_mut() {
            active.remote = None;
            active.pending = None;
        }
    }

    fn apply_offline(&mut self, command: Command) {
        match command {
            Command::Subscribe {
                local,
                route,
                query,
            } => {
                if self.discard_cancelled(local) {
                    return;
                }
                self.local_queries.insert(local, query.clone());
                let active = self.active.entry(query).or_insert_with(|| ActiveQuery {
                    pending: None,
                    routes: HashMap::new(),
                    remote: None,
                    latest: None,
                });
                active.routes.insert(local, route);
                if let Some(bytes) = &active.latest {
                    self.sink
                        .publish(route.owner, route.generation, local, bytes.clone());
                }
            }
            Command::Unsubscribe { local } => {
                self.unsubscribe_local(local);
            }
            Command::Request { local, route, .. } => {
                if !self.discard_cancelled(local) {
                    self.sink.complete(
                        route.owner,
                        route.generation,
                        local,
                        Err(Error::Backend(
                            "SPM unavailable; request was not dispatched".into(),
                        )),
                    );
                }
            }
            Command::CancelOperation { local } => self.cancel_operation(local),
        }
    }

    fn remove_local(&mut self, local: Token) -> Option<SubscriptionId> {
        let query = self.local_queries.remove(&local)?;
        let active = self.active.get_mut(&query)?;
        active.routes.remove(&local);
        if active.routes.is_empty() {
            let remote = active.remote;
            self.active.remove(&query);
            remote
        } else {
            None
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    async fn connected(
        &mut self,
        pipe: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
        cancel: &CancellationToken,
    ) -> Result<(), ()> {
        let (reader, mut writer) = tokio::io::split(pipe);
        let hello_id = RequestId::new();
        write_envelope(
            &mut writer,
            &Envelope {
                protocol_major: PROTOCOL_MAJOR,
                protocol_minor: PROTOCOL_MINOR,
                daemon_session: None,
                request_id: Some(hello_id),
                subscription_id: None,
                revision: None,
                body: Body::Request(Request::Hello(HelloRequest {
                    client_build: env!("CARGO_PKG_VERSION").into(),
                    protocol_major: PROTOCOL_MAJOR,
                    protocol_minor: PROTOCOL_MINOR,
                    features: BTreeSet::from([
                        Feature::Multiplexing,
                        Feature::Pagination,
                        Feature::Navigation,
                        Feature::Briefing,
                    ]),
                })),
            },
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "transport.hello_write_failed");
        })?;
        // Dedicated reader task: owns the read half and the framing state so a
        // command waking the select loop can no longer discard a half-read
        // frame. Complete envelopes arrive through the channel instead.
        let (envelope_tx, mut envelope_rx) = mpsc::channel::<Envelope>(32);
        let reader_task = spawn_reader(reader, envelope_tx);
        let result = async {
            let hello =
                match tokio::time::timeout(std::time::Duration::from_secs(10), envelope_rx.recv())
                    .await
                {
                    Ok(Some(envelope)) => envelope,
                    Ok(None) => {
                        tracing::warn!("transport.hello_eof");
                        return Ok(());
                    }
                    Err(_) => {
                        tracing::warn!("transport.hello_timeout");
                        return Err(());
                    }
                };
            hello.validate(Direction::ServerToClient).map_err(|error| {
                tracing::warn!(%error, "transport.hello_validate_failed");
            })?;
            let Body::Response(Response::Hello(response)) = hello.body else {
                tracing::warn!("transport.hello_unexpected_body");
                return Err(());
            };
            if hello.request_id != Some(hello_id) {
                tracing::warn!(
                    expected = ?hello_id,
                    got = ?hello.request_id,
                    "transport.hello_request_id_mismatch"
                );
                return Err(());
            }
            if response.protocol_major != PROTOCOL_MAJOR || response.protocol_minor > PROTOCOL_MINOR
            {
                tracing::warn!(
                    peer_major = response.protocol_major,
                    peer_minor = response.protocol_minor,
                    client_major = PROTOCOL_MAJOR,
                    client_minor = PROTOCOL_MINOR,
                    "transport.protocol_version_mismatch"
                );
                return Err(());
            }
            self.peer_minor = response.protocol_minor;
            let session_changed = self.daemon_session != Some(response.daemon_session);
            self.daemon_session = Some(response.daemon_session);
            self.reset_remote();
            if session_changed {
                for active in self.active.values_mut() {
                    active.latest = None;
                }
            }
            self.set_state(ConnectionState::Connected);
            let queries: Vec<_> = self.active.keys().cloned().collect();
            for query in queries {
                self.send_subscribe(&mut writer, query).await?;
            }
            let mut deadlines = tokio::time::interval(Duration::from_secs(1));
            deadlines.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut retry = tokio::time::interval(Duration::from_secs(5));
            retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = retry.tick() => self.retry_unbound(&mut writer).await?,
                    _ = deadlines.tick() => self.expire_operations(Instant::now()),
                    _ = cancel.cancelled() => return Ok(()),
                    command = self.receivers.control.recv() => {
                        let Some(command) = command else { return Ok(()) };
                        self.apply_connected(command, &mut writer).await?;
                    }
                    command = self.receivers.data.recv() => {
                        let Some(command) = command else { return Ok(()) };
                        self.apply_connected(command, &mut writer).await?;
                    }
                    incoming = envelope_rx.recv() => {
                        let Some(envelope) = incoming else {
                            // Reader task ended: connection is closed.
                            return Ok(());
                        };
                        envelope.validate(Direction::ServerToClient).map_err(|error| {
                            tracing::warn!(%error, "transport.envelope_validate_failed");
                        })?;
                        if let Some(subscription_id) = self.route_incoming(envelope) {
                            let cleanup = self.request_envelope(RequestId::new(), Request::Unsubscribe(
                                UnsubscribeRequest { subscription_id }))?;
                            write_envelope(&mut writer, &cleanup).await.map_err(|error| {
                                tracing::warn!(%error, "transport.unsubscribe_write_failed");
                            })?;
                        }
                    }
                }
            }
        }
        .await;
        reap_reader(reader_task, Duration::from_secs(2)).await;
        result
    }

    /// A collector may not have committed its first snapshot when we connect.
    async fn retry_unbound(&mut self, writer: &mut (impl AsyncWrite + Unpin)) -> Result<(), ()> {
        let queries: Vec<_> = self
            .active
            .iter()
            .filter(|(_, active)| active.remote.is_none() && active.pending.is_none())
            .map(|(query, _)| query.clone())
            .collect();
        for query in queries {
            self.send_subscribe(writer, query).await?;
        }
        Ok(())
    }

    async fn send_subscribe(
        &mut self,
        writer: &mut (impl AsyncWrite + Unpin),
        query: ProjectQuery,
    ) -> Result<(), ()> {
        let request_id = RequestId::new();
        let envelope = self.request_envelope(
            request_id,
            Request::Subscribe(SubscribeRequest {
                query: query.clone(),
            }),
        )?;
        write_envelope(writer, &envelope).await.map_err(|error| {
            tracing::warn!(%error, ?request_id, ?query, "transport.send_subscribe_write_failed");
        })?;
        if let Some(active) = self.active.get_mut(&query) {
            active.pending = Some(request_id);
        }
        self.pending_subscribes.insert(request_id, query);
        Ok(())
    }

    async fn apply_connected(
        &mut self,
        command: Command,
        writer: &mut (impl AsyncWrite + Unpin),
    ) -> Result<(), ()> {
        match command {
            Command::Subscribe {
                local,
                route,
                query,
            } => {
                if self.discard_cancelled(local) {
                    return Ok(());
                }
                self.local_queries.insert(local, query.clone());
                if let Some(active) = self.active.get_mut(&query) {
                    active.routes.insert(local, route);
                    if let Some(bytes) = &active.latest {
                        self.sink
                            .publish(route.owner, route.generation, local, bytes.clone());
                    }
                } else {
                    self.active.insert(
                        query.clone(),
                        ActiveQuery {
                            pending: None,
                            routes: HashMap::from([(local, route)]),
                            remote: None,
                            latest: None,
                        },
                    );
                    self.send_subscribe(writer, query).await?;
                }
            }
            Command::Unsubscribe { local } => {
                if let Some(remote) = self.unsubscribe_local(local) {
                    self.remote_queries.remove(&remote);
                    let request_id = RequestId::new();
                    let envelope = self.request_envelope(
                        request_id,
                        Request::Unsubscribe(UnsubscribeRequest {
                            subscription_id: remote,
                        }),
                    )?;
                    write_envelope(writer, &envelope).await.map_err(|error| {
                        tracing::warn!(
                            %error,
                            ?request_id,
                            subscription_id = ?remote,
                            "transport.unsubscribe_write_failed"
                        );
                    })?;
                }
            }
            Command::Request {
                local,
                route,
                request,
            } => {
                if self.discard_cancelled(local) {
                    return Ok(());
                }
                if self.pending_operations.len() >= MAX_OPERATIONS {
                    self.sink
                        .complete(route.owner, route.generation, local, Err(Error::Exhausted));
                    return Ok(());
                }
                if request.method().minimum_minor() > self.peer_minor {
                    self.sink.complete(
                        route.owner,
                        route.generation,
                        local,
                        Err(Error::Backend(
                            "backend does not support delivery planning protocol".into(),
                        )),
                    );
                    return Ok(());
                }
                let request_id = RequestId::new();
                let method = request.method();
                let envelope = self.request_envelope(request_id, request)?;
                if let Err(error) = envelope.validate(Direction::ClientToServer) {
                    self.sink.complete(
                        route.owner,
                        route.generation,
                        local,
                        Err(Error::Invalid(error.to_string())),
                    );
                    return Ok(());
                }
                // Register before writing: partial writes have an indeterminate outcome.
                let sent_at = Instant::now();
                self.pending_operations.insert(
                    request_id,
                    PendingOperation {
                        local,
                        route,
                        method,
                        sent_at,
                        deadline: sent_at + OPERATION_TIMEOUT,
                    },
                );
                write_envelope(writer, &envelope).await.map_err(|error| {
                    tracing::warn!(
                        %error,
                        ?request_id,
                        ?method,
                        token = local.0,
                        "transport.request_write_failed"
                    );
                })?;
            }
            Command::CancelOperation { local } => self.cancel_operation(local),
        }
        Ok(())
    }

    fn request_envelope(&self, request_id: RequestId, request: Request) -> Result<Envelope, ()> {
        Ok(Envelope {
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: self.peer_minor,
            daemon_session: self.daemon_session,
            request_id: Some(request_id),
            subscription_id: None,
            revision: None,
            body: Body::Request(request),
        })
    }

    fn route_incoming(&mut self, envelope: Envelope) -> Option<SubscriptionId> {
        if envelope.daemon_session != self.daemon_session
            || envelope.protocol_minor > self.peer_minor
        {
            return None;
        }
        if let Some(request_id) = envelope.request_id
            && let Some(operation) = self.pending_operations.remove(&request_id)
        {
            let rtt_ms = operation.sent_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
            let result = match &envelope.body {
                Body::Response(response) if response.method() == operation.method => {
                    serde_json::to_vec(&envelope)
                        .map(Arc::<[u8]>::from)
                        .map_err(|error| Error::Invalid(error.to_string()))
                }
                Body::Error(error) => Err(Error::Backend(format!(
                    "{:?}: {}",
                    error.code, error.message
                ))),
                _ => Err(Error::Invalid("unexpected action response method".into())),
            };
            if result.is_ok() {
                self.sink.record_rpc_ok(rtt_ms);
            } else {
                self.sink.record_rpc_err();
            }
            self.sink.complete(
                operation.route.owner,
                operation.route.generation,
                operation.local,
                result,
            );
            return None;
        }
        if let Body::Error(error) = &envelope.body
            && let Some(request_id) = envelope.request_id
            && let Some(query) = self.pending_subscribes.remove(&request_id)
        {
            tracing::warn!(
                request_id = ?request_id,
                code = ?error.code,
                message = %error.message,
                query = ?query,
                "subscribe.rejected"
            );
            if let Some(active) = self.active.get_mut(&query)
                && active.pending == Some(request_id)
            {
                active.pending = None;
            }
            return None;
        }
        if let Body::Response(Response::Subscribe(response)) = &envelope.body {
            if let Some(request_id) = envelope.request_id {
                tracing::info!(request_id = ?request_id, subscription_id = ?response.subscription_id, "subscribe.acknowledged");
                if let Some(query) = self.pending_subscribes.remove(&request_id) {
                    if response.accepted_query != query
                        || self
                            .active
                            .get(&query)
                            .is_none_or(|active| active.pending != Some(request_id))
                    {
                        return Some(response.subscription_id);
                    }
                    self.remote_queries
                        .insert(response.subscription_id, query.clone());
                    if let Some(active) = self.active.get_mut(&query) {
                        active.pending = None;
                        active.remote = Some(response.subscription_id);
                    }
                }
            }
            return None;
        }
        if matches!(&envelope.body, Body::Event(Event::OperationCompleted(_))) {
            // RefreshEvents is not negotiated. An operation notification is not
            // a subscription snapshot, nor an uncorrelated global completion.
            return None;
        }
        let remote = envelope.subscription_id?;
        let query = self.remote_queries.get(&remote).cloned()?;
        let scope_matches = match &envelope.body {
            Body::Event(Event::Snapshot(v)) => {
                query.view != spm_contracts::ViewKind::Board
                    && v.project_id == query.project_id
                    && v.delivery_scope_id == query.delivery_scope_id
            }
            Body::Event(Event::Board(v)) => {
                query.view == spm_contracts::ViewKind::Board
                    && v.project_id == query.project_id
                    && v.delivery_scope_id == query.delivery_scope_id
            }
            _ => false,
        };
        if !scope_matches {
            return None;
        }
        let Ok(bytes) = serde_json::to_vec(&envelope).map(Arc::<[u8]>::from) else {
            return None;
        };
        tracing::debug!(
            revision = envelope.revision.map(|r| r.0).unwrap_or(0),
            query = ?query,
            "snapshot.received"
        );
        if let Some(active) = self.active.get_mut(&query) {
            // Late same-session snapshots cannot replace a newer visible revision.
            if let Some(latest) = &active.latest
                && let Ok(previous) = serde_json::from_slice::<Envelope>(latest)
                && previous.daemon_session == envelope.daemon_session
                && previous.revision >= envelope.revision
            {
                return None;
            }
            active.latest = Some(bytes.clone());
            for (local, route) in &active.routes {
                self.sink
                    .publish(route.owner, route.generation, *local, bytes.clone());
            }
        }
        None
    }

    fn cancel_operation(&mut self, local: Token) {
        let id = self
            .pending_operations
            .iter()
            .find(|(_, operation)| operation.local == local)
            .map(|(id, _)| *id);
        if let Some(id) = id {
            self.pending_operations.remove(&id);
        } else {
            self.cancelled_tokens.insert(local);
            if self.cancelled_tokens.len() > 4096 {
                self.cancelled_tokens.clear();
                tracing::warn!("transport.cancelled_tokens_overflow");
            }
        }
    }

    fn fail_operations(&mut self, message: &str) {
        let count = self.pending_operations.len();
        if count > 0 {
            tracing::warn!(count, reason = %message, "transport.operations_failed");
        }
        for (_, operation) in self.pending_operations.drain() {
            self.sink.complete(
                operation.route.owner,
                operation.route.generation,
                operation.local,
                Err(Error::Backend(message.into())),
            );
        }
    }

    fn expire_operations(&mut self, now: Instant) {
        let expired: Vec<_> = self
            .pending_operations
            .iter()
            .filter(|(_, operation)| operation.deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        if !expired.is_empty() {
            tracing::warn!(
                count = expired.len(),
                reason = "operation timed out; remote outcome unknown",
                "transport.operations_expired"
            );
        }
        for id in expired {
            if let Some(operation) = self.pending_operations.remove(&id) {
                self.sink.record_rpc_timeout();
                self.sink.complete(
                    operation.route.owner,
                    operation.route.generation,
                    operation.local,
                    Err(Error::Backend(
                        "operation timed out; remote outcome unknown".into(),
                    )),
                );
            }
        }
    }
}

#[cfg(test)]
mod redact_tests {
    use super::redact_endpoint;

    #[test]
    fn masks_windows_user_sid_segments() {
        assert_eq!(
            redact_endpoint(r"\\.\pipe\spm-S-1-5-21-1234567890-2345678901-3456789012-500"),
            r"\\.\pipe\spm-S-1-5-...-REDACTED"
        );
        assert_eq!(
            redact_endpoint(r"\\.\pipe\spm-S-1-5-21-111-222-333-1001-main"),
            r"\\.\pipe\spm-S-1-5-...-REDACTED-main"
        );
        assert_eq!(redact_endpoint(r"\\.\pipe\spm-local"), r"\\.\pipe\spm-local");
        assert_eq!(redact_endpoint("S-1-5-18"), "S-1-5-18");
    }
}

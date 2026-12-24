use crate::fence_window::PanelHandle;
use pecofence_core::PanelSpec;
use pecofence_plugin_api::*;
use pecofence_plugin_kernel::{ScopeKind, ScopeTree, ServiceKey, ServiceRegistry, TaskSupervisor};
use pecofence_spm_transport::{self as spm_transport, PipeIpc, PipeState};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RENDER: ServiceKey<dyn RenderService> = ServiceKey::new("host", "render", 1);
const THEME: ServiceKey<dyn ThemeService> = ServiceKey::new("host", "theme", 1);
const IPC: ServiceKey<dyn IpcService> = ServiceKey::new("host", "ipc", 1);
const NAVIGATION: ServiceKey<dyn NavigationService> = ServiceKey::new("host", "navigation", 1);
const CLIPBOARD: ServiceKey<dyn ClipboardService> = ServiceKey::new("host", "clipboard", 1);

pub(super) const TIMER_PANEL_WAKE: usize = 57;

fn spm_endpoint(
    user_sid: String,
    windows_session_id: u32,
    instance: Option<&str>,
) -> std::result::Result<String, spm_contracts::ContractError> {
    spm_contracts::v2_pipe_name(&spm_contracts::EndpointIdentity {
        user_sid,
        windows_session_id,
        instance: instance
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

mod services;
#[cfg(test)]
mod tests;

pub(in crate::app) use services::PanelHostBridge;
pub(crate) use services::ThemeHost;
use services::{HostClipboard, HostNavigation, HostRender, HostTheme};

struct InstanceRecord {
    provider: String,
    config: serde_json::Value,
    // Logical provider identity survives changes to the native container and mount generation.
    instance_key: InstanceKey,
    scope: ScopeId,
    handle: PanelHandle,
    mount_scope: Option<ScopeId>,
    mount_key: Option<MountKey>,
    drain_started: Option<Instant>,
    wake_at: Option<Instant>,
}

/// Host composition root for provider descriptors, runtime instances, and mount generations.
pub(crate) struct PanelManager {
    providers: HashMap<String, Rc<dyn PanelProvider>>,
    instances: HashMap<u128, InstanceRecord>,
    scopes: ScopeTree,
    services: ServiceRegistry,
    next_activation: u64,
    next_mount_generation: u64,
    _runtime: Arc<tokio::runtime::Runtime>,
    supervisor: Rc<RefCell<TaskSupervisor>>,
    ipc_state: Arc<PipeState>,
    ipc_transport: spm_transport::TransportHandle,
    render_invalidations: Arc<Mutex<HashSet<MountKey>>>,
    plugin_wake_pending: Arc<AtomicBool>,
    theme: Arc<ThemeHost>,
    notify_hwnd: pecofence_platform::HWND,
    holiday_revision: u64,
}

impl PanelManager {
    pub fn new(notify_hwnd: pecofence_platform::HWND) -> Self {
        let mut scopes = ScopeTree::new();
        let root = scopes.root();
        let service_scope = scopes
            .create(root, ScopeKind::Service)
            .expect("root is open");
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("Tokio runtime"));
        let supervisor = Rc::new(RefCell::new(TaskSupervisor::new()));
        let wake_hwnd = notify_hwnd.0 as isize;
        let plugin_wake_pending = Arc::new(AtomicBool::new(false));
        let ipc_wake_pending = plugin_wake_pending.clone();
        let ipc_state = Arc::new(PipeState::new(move || {
            if !ipc_wake_pending.swap(true, Ordering::AcqRel) {
                pecofence_platform::window::post_message(
                    pecofence_platform::HWND(wake_hwnd as *mut core::ffi::c_void),
                    crate::commands::WM_APP_PLUGIN_EVENT,
                    0,
                    0,
                );
            }
        }));
        let render_invalidations = Arc::new(Mutex::new(HashSet::new()));
        let instance = pecofence_core::brand::var("PECOFENCE_INSTANCE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("SPM_INSTANCE")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            });
        let endpoint = spm_endpoint(
            pecofence_platform::named_pipe::current_user_sid().expect("current process user SID"),
            pecofence_platform::named_pipe::current_windows_session_id()
                .expect("current Windows session ID"),
            instance.as_deref(),
        )
        .expect("valid SPM v2 endpoint identity");
        let (transport, receivers) = spm_transport::channel();
        let service_generation = scopes
            .handle(service_scope)
            .and_then(|scope| scope.generation())
            .expect("service scope is open");
        let actor_handle = transport.clone();
        let actor_state = ipc_state.clone();
        supervisor
            .borrow_mut()
            .spawn_tokio(
                runtime.handle(),
                service_scope,
                service_generation,
                move |cancel| async move {
                    spm_transport::run(endpoint, receivers, actor_handle, actor_state, cancel)
                        .await;
                },
            )
            .expect("SPM transport supervisor capacity");
        let theme = Arc::new(ThemeHost::new());
        let mut services = ServiceRegistry::new();
        services
            .publish(
                RENDER,
                service_scope,
                Box::new(HostRender {
                    pending: render_invalidations.clone(),
                    wake_pending: plugin_wake_pending.clone(),
                    notify_hwnd: notify_hwnd.0 as isize,
                    formats: RefCell::default(),
                }),
            )
            .expect("unique service");
        services
            .publish(
                THEME,
                service_scope,
                Box::new(HostTheme {
                    host: theme.clone(),
                }),
            )
            .expect("unique service");
        services
            .publish(
                IPC,
                service_scope,
                Box::new(PipeIpc {
                    state: ipc_state.clone(),
                    transport: transport.clone(),
                }),
            )
            .expect("unique service");
        services
            .publish(
                NAVIGATION,
                service_scope,
                Box::new(HostNavigation {
                    next_token: AtomicU64::new(1),
                }),
            )
            .expect("unique service");
        services
            .publish(
                CLIPBOARD,
                service_scope,
                Box::new(HostClipboard {
                    next_token: AtomicU64::new(1),
                }),
            )
            .expect("unique service");
        Self {
            providers: HashMap::new(),
            instances: HashMap::new(),
            scopes,
            services,
            next_activation: 1,
            next_mount_generation: 1,
            _runtime: runtime,
            supervisor,
            ipc_state,
            ipc_transport: transport,
            render_invalidations,
            plugin_wake_pending,
            theme,
            notify_hwnd,
            holiday_revision: pecofence_plugin_widgets::holidays::revision(),
        }
    }

    pub fn set_animations(&self, enabled: bool) {
        self.theme.set_animations(enabled);
    }

    pub fn theme_host(&self) -> &Arc<ThemeHost> {
        &self.theme
    }

    pub fn descriptor(&self, provider: &str) -> Option<ProviderDescriptor> {
        self.providers.get(provider).map(|p| p.descriptor())
    }

    pub fn register_provider(&mut self, provider: Rc<dyn PanelProvider>) -> Result<()> {
        let id = provider.descriptor().id.to_string();
        if self.providers.contains_key(&id) {
            return Err(Error::Duplicate);
        }
        self.providers.insert(id, provider);
        Ok(())
    }

    pub fn resolve(&mut self, spec: &PanelSpec) -> Result<PanelHandle> {
        let id = spec.instance_id.as_u128();
        if let Some(record) = self.instances.get(&id)
            && record.provider == spec.provider
            && record.config == spec.config
            && record.drain_started.is_none()
        {
            debug_assert_eq!(record.instance_key, record.handle.key());
            return Ok(record.handle.clone());
        }
        if let Some(old) = self.instances.get_mut(&id) {
            if let Some(started) = old.drain_started {
                let report = self.supervisor.borrow_mut().poll_scope(old.scope);
                if report.pending == 0 && report.native_pending == 0 {
                    self.scopes.finish_dispose(old.scope)?;
                    self.instances.remove(&id);
                } else if started.elapsed() >= Duration::from_secs(5) {
                    tracing::error!(
                        provider = %old.provider,
                        instance_id = id,
                        reason = "resolve_drain_timeout",
                        "quarantining panel scope after 5s drain deadline"
                    );
                    self.scopes.local(old.scope)?.quarantine();
                    return Err(Error::Backend(
                        "previous panel activation exceeded the 5 second drain deadline".into(),
                    ));
                } else {
                    return Err(Error::Backend(
                        "previous panel activation is draining".into(),
                    ));
                }
            } else {
                old.handle.stop(StopReason::Reconfigured);
                self.scopes.begin_stop(old.scope)?;
                self.supervisor.borrow().cancel_scope(old.scope);
                old.drain_started = Some(Instant::now());
                return Err(Error::Backend(
                    "previous panel activation entered drain".into(),
                ));
            }
        }
        let activation_started = Instant::now();
        tracing::info!(provider = %spec.provider, instance_id = id, "panel.activation_requested");
        let result = (|| -> Result<PanelHandle> {
            let provider =
                self.providers.get(&spec.provider).cloned().ok_or_else(|| {
                    Error::Invalid(format!("unknown panel provider {}", spec.provider))
                })?;
            let plugin_scope = self
                .scopes
                .create(self.scopes.root(), ScopeKind::Provider)?;
            let instance_scope = self.scopes.create(plugin_scope, ScopeKind::Instance)?;
            let mount_scope = self.scopes.create(instance_scope, ScopeKind::Mount)?;
            let activation = self.next_activation;
            self.next_activation = self
                .next_activation
                .checked_add(1)
                .ok_or(Error::Exhausted)?;
            let scope = self.scopes.handle(instance_scope)?;
            let context = PluginContext {
                scope: scope.clone(),
                render: self
                    .services
                    .resolve(RENDER, instance_scope, scope.clone())?,
                theme: self
                    .services
                    .resolve(THEME, instance_scope, scope.clone())?,
                ipc: self.services.resolve(IPC, instance_scope, scope.clone())?,
                navigation: Some(
                    self.services
                        .resolve(NAVIGATION, instance_scope, scope.clone())?,
                ),
                clipboard: Some(
                    self.services
                        .resolve(CLIPBOARD, instance_scope, scope.clone())?,
                ),
            };
            let bytes = Arc::from(
                serde_json::to_vec(&spec.config)
                    .map_err(|error| Error::Invalid(error.to_string()))?,
            );
            let key = InstanceKey { id, activation };
            let generation = self.next_mount_generation;
            self.next_mount_generation = self
                .next_mount_generation
                .checked_add(1)
                .ok_or(Error::Exhausted)?;
            let mount_key = MountKey {
                instance: key,
                generation,
            };
            let mut transaction = pecofence_plugin_kernel::ActivationTransaction::begin();
            if let Err(failure) = transaction.create(|| {
                provider.create(
                    context,
                    CreatePanel {
                        key,
                        config: PanelConfig {
                            version: spec.config_version,
                            bytes,
                        },
                    },
                )
            }) {
                let _ = self.scopes.begin_stop(plugin_scope);
                let _ = self.scopes.finish_dispose(plugin_scope);
                let _ = self.scopes.remove_disposed_subtree(plugin_scope);
                return Err(failure.into());
            }
            if let Err(failure) = transaction.attach_initial(Some(MountContext {
                key: mount_key,
                scope: self.scopes.handle(mount_scope)?,
                viewport: RectDip::default(),
                dpi: 96,
            })) {
                transaction.rollback(failure.clone());
                let _ = self.scopes.begin_stop(plugin_scope);
                let _ = self.scopes.finish_dispose(plugin_scope);
                let _ = self.scopes.remove_disposed_subtree(plugin_scope);
                return Err(failure.into());
            }
            let (panel, _) = transaction.commit().map_err(Error::from)?;
            let handle = PanelHandle::new(key, panel);
            let wake_at = handle
                .next_wake_after()
                .and_then(|delay| Instant::now().checked_add(delay.max(Duration::from_millis(10))));
            self.instances.insert(
                id,
                InstanceRecord {
                    provider: spec.provider.clone(),
                    config: spec.config.clone(),
                    instance_key: key,
                    scope: instance_scope,
                    handle: handle.clone(),
                    mount_scope: Some(mount_scope),
                    mount_key: Some(mount_key),
                    drain_started: None,
                    wake_at,
                },
            );
            self.arm_next_wake();
            Ok(handle)
        })();
        let elapsed_ms = activation_started.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok(handle) => {
                tracing::info!(
                    provider = %spec.provider,
                    instance_id = id,
                    elapsed_ms = %format_args!("{elapsed_ms:.1}"),
                    "panel.activation_completed"
                );
                Ok(handle)
            }
            Err(error) => {
                tracing::warn!(
                    provider = %spec.provider,
                    instance_id = id,
                    elapsed_ms = %format_args!("{elapsed_ms:.1}"),
                    %error,
                    "panel.activation_failed"
                );
                Err(error)
            }
        }
    }

    /// Delivers a first-party context to the instances of one provider (or to one instance).
    /// Each instance answers with its own update; unknown topics are ignored by the panel.
    pub fn context(
        &self,
        provider: &str,
        id: Option<u128>,
        topic: &str,
        json: &str,
    ) -> Vec<(InstanceKey, PanelUpdate)> {
        self.instances
            .values()
            .filter(|r| {
                r.provider == provider
                    && r.drain_started.is_none()
                    && id.is_none_or(|id| r.instance_key.id == id)
            })
            .filter_map(|r| {
                r.handle
                    .event(PanelEvent::Context {
                        topic: topic.into(),
                        json: json.into(),
                    })
                    .ok()
                    .map(|update| (r.instance_key, update))
            })
            .collect()
    }

    pub fn open_panel(&mut self, spec: &PanelSpec) -> Result<PanelHandle> {
        self.resolve(spec)
    }

    pub fn persist_config(
        &mut self,
        key: InstanceKey,
        bytes: Arc<[u8]>,
    ) -> Result<serde_json::Value> {
        if bytes.len() > 64 * 1024 {
            return Err(Error::Invalid("panel configuration exceeds 64 KiB".into()));
        }
        let config: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| Error::Invalid(e.to_string()))?;
        let record = self.instances.get_mut(&key.id).ok_or(Error::Closed)?;
        if record.instance_key.activation != key.activation || record.drain_started.is_some() {
            return Err(Error::Revoked);
        }
        let provider = self.providers.get(&record.provider).ok_or(Error::Closed)?;
        provider.validate(&PanelConfig {
            version: provider.descriptor().config_major,
            bytes,
        })?;
        record.config = config.clone();
        Ok(config)
    }

    pub fn submit_text(&self, key: InstanceKey, action: u64, text: String) -> Result<PanelUpdate> {
        let record = self.instances.get(&key.id).ok_or(Error::Closed)?;
        if record.instance_key.activation != key.activation || record.drain_started.is_some() {
            return Err(Error::Revoked);
        }
        record
            .handle
            .event(PanelEvent::TextSubmitted { action, text })
    }

    pub fn set_exposure(&mut self, id: u128, exposure: Exposure) -> Result<()> {
        let record = self
            .instances
            .get(&id)
            .ok_or_else(|| Error::Invalid("unknown panel instance".into()))?;
        record
            .handle
            .set_container_state(Grouping::Single, exposure, exposure != Exposure::Hidden);
        Ok(())
    }

    pub fn close_panel(&mut self, id: u128, reason: StopReason) -> Result<bool> {
        let Some(record) = self.instances.get_mut(&id) else {
            return Ok(false);
        };
        if record.drain_started.is_some() {
            return Ok(false);
        }
        if let Some(key) = record.mount_key.take() {
            record.handle.unmount(key);
        }
        if let Some(scope) = record.mount_scope.take() {
            let _ = self.scopes.begin_stop(scope);
            self.supervisor.borrow().cancel_scope(scope);
        }
        record.handle.stop(reason);
        for (token, subscription) in self.ipc_state.remove_scope(record.scope) {
            if subscription {
                let _ = self.ipc_transport.unsubscribe(token);
            } else {
                let _ = self.ipc_transport.cancel_operation(token);
            }
        }
        self.scopes.begin_stop(record.scope)?;
        self.supervisor.borrow().cancel_scope(record.scope);
        record.drain_started = Some(Instant::now());
        record.wake_at = None;
        self.arm_next_wake();
        Ok(true)
    }

    pub fn attach_mount(
        &mut self,
        id: u128,
        viewport: RectDip,
        dpi: u32,
        _presentation: Presentation,
    ) -> Result<MountKey> {
        let record = self.instances.get_mut(&id).ok_or(Error::Closed)?;
        if record.mount_key.is_some() || record.drain_started.is_some() {
            return Err(Error::Duplicate);
        }
        let scope = self.scopes.create(record.scope, ScopeKind::Mount)?;
        let generation = self.next_mount_generation;
        self.next_mount_generation = self
            .next_mount_generation
            .checked_add(1)
            .ok_or(Error::Exhausted)?;
        let key = MountKey {
            instance: record.instance_key,
            generation,
        };
        if let Err(error) = record.handle.mount(MountContext {
            key,
            scope: self.scopes.handle(scope)?,
            viewport,
            dpi,
        }) {
            let _ = self.scopes.begin_stop(scope);
            let _ = self.scopes.finish_dispose(scope);
            let _ = self.scopes.remove_disposed_subtree(scope);
            return Err(error);
        }
        record.mount_scope = Some(scope);
        record.mount_key = Some(key);
        record.wake_at = record
            .handle
            .next_wake_after()
            .and_then(|delay| Instant::now().checked_add(delay.max(Duration::from_millis(10))));
        self.arm_next_wake();
        Ok(key)
    }

    pub fn detach_mount(&mut self, id: u128) -> Result<bool> {
        let record = self.instances.get_mut(&id).ok_or(Error::Closed)?;
        let Some(key) = record.mount_key.take() else {
            return Ok(false);
        };
        record.handle.unmount(key);
        record.wake_at = None;
        if let Some(scope) = record.mount_scope.take() {
            self.scopes.begin_stop(scope)?;
            self.supervisor.borrow().cancel_scope(scope);
            let report = self.supervisor.borrow_mut().poll_scope(scope);
            if report.pending == 0 && report.native_pending == 0 {
                self.scopes.finish_dispose(scope)?;
                self.scopes.remove_disposed_subtree(scope)?;
            }
        }
        self.arm_next_wake();
        Ok(true)
    }

    pub fn reconcile_fences(&mut self, desired: &[PanelSpec]) -> Vec<(u128, Result<PanelHandle>)> {
        let wanted: HashSet<_> = desired
            .iter()
            .map(|spec| spec.instance_id.as_u128())
            .collect();
        let stale: Vec<_> = self
            .instances
            .keys()
            .copied()
            .filter(|id| *id != super::ci_entry::MONITOR_ID && !wanted.contains(id))
            .collect();
        for id in stale {
            let _ = self.close_panel(id, StopReason::Deleted);
        }
        desired
            .iter()
            .map(|spec| (spec.instance_id.as_u128(), self.open_panel(spec)))
            .collect()
    }

    /// Dispose instances no longer present in the saved layout without activating
    /// inactive tabs. Their timers and subscriptions stop with the instance.
    pub fn retain_specs(&mut self, desired: &[PanelSpec]) {
        let wanted: HashSet<_> = desired
            .iter()
            .map(|spec| spec.instance_id.as_u128())
            .collect();
        let stale: Vec<_> = self
            .instances
            .keys()
            .copied()
            .filter(|id| *id != super::ci_entry::MONITOR_ID && !wanted.contains(id))
            .collect();
        for id in stale {
            let _ = self.close_panel(id, StopReason::Deleted);
        }
    }

    pub fn poll(&mut self) -> HashMap<InstanceKey, PanelUpdate> {
        let mut updates = self.poll_events();
        for (key, update) in self.poll_wakes() {
            updates.entry(key).or_default().merge(update);
        }
        let draining: Vec<_> = self
            .instances
            .iter()
            .filter_map(|(id, record)| {
                record
                    .drain_started
                    .map(|started| (*id, record.provider.clone(), record.scope, started))
            })
            .collect();
        for (id, provider, scope, started) in draining {
            let report = self.supervisor.borrow_mut().poll_scope(scope);
            if report.pending == 0 && report.native_pending == 0 {
                let provider_scope = self.scopes.parent(scope);
                let _ = self.scopes.finish_dispose(scope);
                if let Some(provider_scope) = provider_scope {
                    let _ = self.scopes.finish_dispose(provider_scope);
                    let _ = self.scopes.remove_disposed_subtree(provider_scope);
                }
                self.instances.remove(&id);
            } else if started.elapsed() >= Duration::from_secs(5) {
                tracing::error!(
                    provider = %provider,
                    instance_id = id,
                    reason = "poll_drain_timeout",
                    "quarantining panel scope after 5s drain deadline"
                );
                let _ = self.scopes.local(scope).map(|scope| scope.quarantine());
            }
        }
        updates
    }

    /// The UI thread owns one Win32 timer for all provider wake-ups. No worker
    /// thread or IPC round trip is needed for local time-based panels.
    fn arm_next_wake(&self) {
        let Some(next) = self
            .instances
            .values()
            .filter_map(|record| record.wake_at)
            .min()
        else {
            pecofence_platform::window::kill_timer(self.notify_hwnd, TIMER_PANEL_WAKE);
            return;
        };
        let millis = next
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(10, u32::MAX as u128) as u32;
        pecofence_platform::window::set_timer(self.notify_hwnd, TIMER_PANEL_WAKE, millis);
    }

    fn poll_wakes(&mut self) -> HashMap<InstanceKey, PanelUpdate> {
        let now = Instant::now();
        let mut updates: HashMap<InstanceKey, PanelUpdate> = HashMap::new();
        let mut fired = false;
        for record in self.instances.values_mut() {
            if record.drain_started.is_some() || !record.wake_at.is_some_and(|at| at <= now) {
                continue;
            }
            fired = true;
            let result = record.handle.event(PanelEvent::Wake);
            record.wake_at = record
                .handle
                .next_wake_after()
                .and_then(|delay| Instant::now().checked_add(delay.max(Duration::from_millis(10))));
            match result {
                Ok(update) => updates
                    .entry(record.handle.key())
                    .or_default()
                    .merge(update),
                Err(error) => tracing::warn!(%error, "panel wake rejected"),
            }
        }
        if fired {
            self.arm_next_wake();
        }
        updates
    }

    /// Re-read one instance's wake interval after input changed its state. An earlier
    /// pending wake is kept so a clock tick is never postponed by a click.
    pub fn refresh_wake(&mut self, key: InstanceKey) {
        let Some(record) = self
            .instances
            .values_mut()
            .find(|record| record.instance_key == key && record.drain_started.is_none())
        else {
            return;
        };
        let requested = record
            .handle
            .next_wake_after()
            .and_then(|delay| Instant::now().checked_add(delay.max(Duration::from_millis(10))));
        record.wake_at = match (record.wake_at, requested) {
            (Some(current), Some(requested)) => Some(current.min(requested)),
            (current, requested) => requested.or(current),
        };
        self.arm_next_wake();
    }

    pub fn time_changed(&mut self) {
        let now = Instant::now();
        for record in self.instances.values_mut() {
            if record.wake_at.is_some() && record.drain_started.is_none() {
                record.wake_at = Some(now);
            }
        }
        if !self.plugin_wake_pending.swap(true, Ordering::AcqRel) {
            pecofence_platform::window::post_message(
                self.notify_hwnd,
                crate::commands::WM_APP_PLUGIN_EVENT,
                0,
                0,
            );
        }
    }

    pub fn shutdown(&mut self) {
        let ids: Vec<u128> = self.instances.keys().copied().collect();
        for id in ids {
            let _ = self.close_panel(id, StopReason::Shutdown);
        }
    }

    pub fn poll_events(&mut self) -> HashMap<InstanceKey, PanelUpdate> {
        self.plugin_wake_pending.store(false, Ordering::Release);
        let events = self.ipc_state.drain();
        let mut updates: HashMap<InstanceKey, PanelUpdate> = HashMap::new();
        let holiday_revision = pecofence_plugin_widgets::holidays::revision();
        if self.holiday_revision != holiday_revision {
            self.holiday_revision = holiday_revision;
            for record in self.instances.values().filter(|r| {
                r.provider == pecofence_plugin_widgets::CALENDAR_PROVIDER
                    && r.drain_started.is_none()
            }) {
                updates
                    .entry(record.handle.key())
                    .or_default()
                    .merge(PanelUpdate {
                        commands: vec![HostCommand::Invalidate],
                        relayout: false,
                    });
            }
        }
        for event in events {
            if !self.ipc_state.claim(&event) {
                continue;
            }
            let Some(record) = self
                .instances
                .values()
                .find(|record| record.scope == event.scope)
            else {
                continue;
            };
            let current_generation = self
                .scopes
                .handle(record.scope)
                .and_then(|scope| scope.generation());
            if current_generation != Ok(event.generation) {
                continue;
            }
            match record.handle.event(event.event) {
                Ok(update) => updates
                    .entry(record.handle.key())
                    .or_default()
                    .merge(update),
                Err(error) => tracing::warn!(%error, "plugin IPC event rejected"),
            }
        }
        let invalidations: Vec<_> = self
            .render_invalidations
            .lock()
            .map(|mut pending| pending.drain().collect())
            .unwrap_or_default();
        for mount in invalidations {
            if let Some(record) = self.instances.get(&mount.instance.id)
                && record.mount_key == Some(mount)
                && record.drain_started.is_none()
            {
                updates
                    .entry(mount.instance)
                    .or_default()
                    .merge(PanelUpdate {
                        commands: vec![HostCommand::Invalidate],
                        relayout: false,
                    });
            }
        }
        updates
    }
}

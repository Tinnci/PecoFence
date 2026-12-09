//! Shared helpers for SPM `PanelInstance` implementations.

use crate::board::text::HostMeasure;
use pecofence_plugin_api::{
    Capability, PluginContext, ProviderDescriptor, RenderService, Result, TextSpec, Token,
    design::ContentScale, scene::SceneNode,
};
use spm_contracts::Request;
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub(crate) const fn spm_descriptor(
    id: &'static str,
    display_name: &'static str,
    config_major: u16,
) -> ProviderDescriptor {
    ProviderDescriptor {
        id,
        display_name,
        api_major: 1,
        config_major,
        required_services: &["render", "theme", "ipc"],
        grid: None,
        auto_edit_on_create: false,
    }
}

pub(crate) fn send_request(ctx: &PluginContext, request: &Request) -> Result<Result<Token>> {
    let bytes = crate::encode_request(request)?;
    Ok(ctx.ipc.with(|ipc| ipc.send(&ctx.scope, bytes)))
}

pub(crate) fn cancel_pending(ctx: &PluginContext, pending: &mut HashSet<Token>) {
    for token in pending.drain() {
        let _ = ctx.ipc.with(|ipc| ipc.cancel(token));
    }
}

pub(crate) fn refresh_due(
    enabled: bool,
    cadence: Duration,
    last_refresh: Instant,
) -> Option<Duration> {
    enabled.then(|| {
        cadence
            .saturating_sub(last_refresh.elapsed())
            .max(Duration::from_secs(1))
    })
}

pub(crate) fn scale_nodes(nodes: &mut [SceneNode], scale: ContentScale) {
    for node in nodes {
        node.rect = scale.rect(node.rect);
        node.style.size *= scale.factor();
        node.style.radius *= scale.factor();
    }
}

pub(crate) fn warmup_wake_after(
    stopped: bool,
    chrome_warmup_until: Instant,
    published_chrome: bool,
    refresh_due: impl FnOnce() -> Option<Duration>,
) -> Option<Duration> {
    if stopped {
        return None;
    }
    if Instant::now() < chrome_warmup_until {
        return Some(Duration::from_millis(500));
    }
    if !published_chrome {
        return Some(Duration::from_millis(10));
    }
    refresh_due()
}

pub(crate) fn with_host_measure<R>(
    render: Capability<dyn RenderService>,
    f: impl FnOnce(&HostMeasure<'_>) -> R,
) -> R {
    let measure = move |spec: &TextSpec, width: f32| {
        render
            .with(|r| r.measure(spec, width))
            .ok()
            .map(|m| (m.width, m.height))
    };
    f(&HostMeasure(&measure))
}

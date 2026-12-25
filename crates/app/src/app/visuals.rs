//! Theme / accent / backdrop / icon-variant / shadow / tray-glyph helpers and visual refresh.

use super::App;
use super::fences::work_areas;
use crate::cli::Args;
use crate::commands::WM_APP_WALLPAPER;
use crate::fence_window::{BackdropMode, BackdropSets};
use crate::icons::IconVariant;
use crate::shadow::ShadowStyle;
use pecofence_core::{ContainerId, ThemeSetting, TitleSize};
use pecofence_platform::{monitors, sysparams, theme as systheme, tray, wallpaper, window};
use pecofence_render::fence_chrome::FenceStyle;
use pecofence_render::{Image, MonitorBackdrop, Theme, ThemeMode, WallpaperPosition};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Instant;
use windows_core::Result;

enum WallpaperJobResult {
    Unchanged {
        generation: u64,
    },
    SolidFallback {
        generation: u64,
        signature: String,
        elapsed_ms: u128,
        reason: String,
    },
    Updated {
        generation: u64,
        signature: String,
        backdrops: Vec<MonitorBackdrop>,
        elapsed_ms: u128,
        reason: String,
    },
    Failed {
        generation: u64,
        reason: String,
        error: String,
    },
}

static WALLPAPER_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static WALLPAPER_GEN: AtomicU64 = AtomicU64::new(0);

struct InFlightGuard;
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        WALLPAPER_IN_FLIGHT.store(false, Ordering::Release);
    }
}

fn wallpaper_channel() -> (
    &'static mpsc::Sender<WallpaperJobResult>,
    &'static Mutex<mpsc::Receiver<WallpaperJobResult>>,
) {
    static CHANNEL: OnceLock<(
        mpsc::Sender<WallpaperJobResult>,
        Mutex<mpsc::Receiver<WallpaperJobResult>>,
    )> = OnceLock::new();
    let (tx, rx) = CHANNEL.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        (tx, Mutex::new(rx))
    });
    (tx, rx)
}

/// The theme for `mode`, retinted with the user's accent when it could be read (WinUI
/// AccentFillColorDefault: AccentLight2 on dark, AccentDark1 on light).
pub(super) fn theme_for(
    mode: ThemeMode,
    style: pecofence_core::ThemeStyle,
    accent: Option<&systheme::AccentPalette>,
) -> Theme {
    let mut theme = Theme::for_mode(mode);
    theme = match style {
        pecofence_core::ThemeStyle::Fluent => theme,
        pecofence_core::ThemeStyle::LiquidGlass => theme.with_liquid_glass(),
        pecofence_core::ThemeStyle::Paper => theme.with_paper(),
    };
    if let Some(colors) = systheme::contrast_colors() {
        return theme.with_contrast_colors(colors.window, colors.window_text);
    }
    match accent {
        Some(p) => theme.with_accent(if mode == ThemeMode::Dark {
            p.light2
        } else {
            p.dark1
        }),
        None => theme,
    }
}

pub(super) fn pick_theme_mode(setting: ThemeSetting, args: &Args) -> ThemeMode {
    if args.light {
        return ThemeMode::Light;
    }
    if args.dark {
        return ThemeMode::Dark;
    }
    match setting {
        ThemeSetting::Light => ThemeMode::Light,
        ThemeSetting::Dark => ThemeMode::Dark,
        ThemeSetting::FollowAppMode => {
            if systheme::apps_use_light_theme() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        ThemeSetting::FollowWindowsMode => {
            if systheme::system_uses_light_theme() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
    }
}

/// Developer knob: `PECOFENCE_ACRYLIC="tint_alpha,luminosity_opacity,blur_sigma_px"` overrides the
/// acrylic recipe so the material can be tuned without rebuilding.
fn tuned_tint(
    mut tint: pecofence_render::backdrop::MicaTint,
) -> pecofence_render::backdrop::MicaTint {
    if let Ok(spec) = pecofence_core::brand::var("PECOFENCE_ACRYLIC") {
        let parts: Vec<f32> = spec
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        if let [a, lum, sigma, rest @ ..] = &parts[..] {
            let (a, lum, sigma) = (*a, *lum, *sigma);
            tint.color.a = a;
            tint.luminosity_opacity = lum;
            tint.blur_sigma_dip = sigma;
            if let Some(c) = rest.first() {
                tint.chroma = *c;
            }
            tracing::info!(
                a,
                lum,
                sigma,
                chroma = tint.chroma,
                "acrylic recipe overridden via PECOFENCE_ACRYLIC"
            );
        }
    }
    tint
}

fn wallpaper_snapshot(wallpaper_override: Option<&str>) -> Result<wallpaper::WallpaperSnapshot> {
    let mut snapshot = wallpaper::query()?;
    if let Some(p) = wallpaper_override {
        for m in &mut snapshot.monitors {
            m.path = Some(PathBuf::from(p));
        }
    }
    Ok(snapshot)
}

/// Build from the snapshot we fingerprinted, rather than querying a possibly newer desktop.
/// A transient decode failure leaves the last good background on screen and is retried.
fn build_backdrops(
    theme: &Theme,
    snapshot: &wallpaper::WallpaperSnapshot,
) -> Result<Vec<MonitorBackdrop>> {
    let started = std::time::Instant::now();
    let position = match snapshot.position {
        wallpaper::Position::Center => WallpaperPosition::Center,
        wallpaper::Position::Tile => WallpaperPosition::Tile,
        wallpaper::Position::Stretch => WallpaperPosition::Stretch,
        wallpaper::Position::Fit => WallpaperPosition::Fit,
        wallpaper::Position::Fill => WallpaperPosition::Fill,
        wallpaper::Position::Span => WallpaperPosition::Span,
    };
    // Clear glass needs wallpaper detail for refraction. Acrylic intentionally discards it.
    let downscale = if theme.is_liquid_glass() { 1 } else { 4 };
    let infos = monitors::enumerate();
    let mut decode_time = std::time::Duration::ZERO;
    let mut build_time = std::time::Duration::ZERO;
    let mut out = Vec::new();
    for m in &snapshot.monitors {
        let w = m.rect.right - m.rect.left;
        let h = m.rect.bottom - m.rect.top;
        // IDesktopWallpaper also lists disconnected outputs with an empty rectangle.
        // They must not become a spurious 1px texture over the live monitor's origin.
        if w <= 0 || h <= 0 {
            continue;
        }
        // Blur is specified in DIPs: scale to this monitor's DPI (200 % → twice the pixels).
        let (cx, cy) = (
            (m.rect.left + m.rect.right) / 2,
            (m.rect.top + m.rect.bottom) / 2,
        );
        let dpi = infos
            .iter()
            .find(|i| {
                cx >= i.bounds.left
                    && cx < i.bounds.right
                    && cy >= i.bounds.top
                    && cy < i.bounds.bottom
            })
            .map(|i| i.dpi)
            .unwrap_or(96)
            .max(96);
        let mut tint = if theme.is_liquid_glass() || theme.is_paper() {
            theme.acrylic_tint()
        } else {
            tuned_tint(theme.acrylic_tint())
        };
        tint.blur_sigma_dip *= dpi as f32 / 96.0;
        let image = match &m.path {
            Some(p) => {
                let decode_divisor = if theme.is_liquid_glass() { 1 } else { 2 };
                let decode_started = Instant::now();
                let d = wallpaper::decode_scaled(
                    p,
                    (w as u32 / decode_divisor).max(1),
                    (h as u32 / decode_divisor).max(1),
                )?;
                decode_time += decode_started.elapsed();
                Image {
                    width: d.width,
                    height: d.height,
                    bgra: d.bgra,
                }
            }
            None => Image::solid(1, 1, snapshot.background),
        };
        let build_started = Instant::now();
        let backdrop = MonitorBackdrop::build(
            &image,
            position,
            m.rect.left,
            m.rect.top,
            w,
            h,
            snapshot.background,
            tint,
            downscale,
        );
        build_time += build_started.elapsed();
        out.push(backdrop);
    }
    if out.is_empty() {
        return Err(windows_core::Error::from_hresult(windows_core::HRESULT(
            0x8000000Au32 as i32, // E_PENDING: monitor topology is not ready.
        )));
    }
    tracing::info!(
        ?position,
        elapsed_ms = started.elapsed().as_millis(),
        decode_ms = decode_time.as_millis(),
        build_ms = build_time.as_millis(),
        count = out.len(),
        "backdrops ready"
    );
    Ok(out)
}

/// All fences share one material. A missing wallpaper or the diagnostic override uses the
/// renderer's solid fallback without introducing a second user-facing material.
fn build_snapshot_backdrops(
    theme: &Theme,
    snapshot: &wallpaper::WallpaperSnapshot,
    signature: &str,
) -> Result<Rc<BackdropSets>> {
    if pecofence_core::brand::var_os("PECOFENCE_SOLID").is_some() {
        return Ok(Rc::new(BackdropSets::default()));
    }
    let backdrops = build_backdrops(theme, snapshot)?;
    if signature != snapshot.signature() {
        // Explorer finished replacing the image while WIC read it. Do not cache that read
        // under the old metadata, or a later desktop round trip could resurrect it.
        return Err(windows_core::Error::from_hresult(windows_core::HRESULT(
            0x8000000Au32 as i32, // E_PENDING
        )));
    }
    Ok(Rc::new(BackdropSets {
        acrylic: Rc::new(backdrops),
    }))
}

pub(super) fn build_backdrop_sets(
    theme: &Theme,
    wallpaper_override: Option<&str>,
) -> Result<(Rc<BackdropSets>, String)> {
    let snapshot = wallpaper_snapshot(wallpaper_override)?;
    let signature = snapshot.signature();
    let backdrops = build_snapshot_backdrops(theme, &snapshot, &signature)?;
    Ok((backdrops, signature))
}

pub(super) fn backdrop_mode_for(b: pecofence_core::Backdrop) -> BackdropMode {
    match b {
        pecofence_core::Backdrop::Acrylic => BackdropMode::Acrylic,
    }
}

pub(super) fn icon_variant_for(s: &pecofence_core::IconSettings) -> IconVariant {
    IconVariant {
        tint: s.tint_rgb,
        tint_strength: (s.tint_strength.clamp(0.0, 1.0) * 100.0).round() as u8,
        chameleon: s.chameleon,
    }
}

pub(super) fn fence_style_for(f: &pecofence_core::FenceSnapshot) -> FenceStyle {
    let a = f.appearance.as_ref();
    let rgb = |c: [u8; 3]| pecofence_render::ColorF::from_rgba8(c[0], c[1], c[2], 0xFF);
    FenceStyle {
        tint: a.and_then(|a| a.tint_rgb).map(rgb),
        title_color: a.and_then(|a| a.title_rgb).map(rgb),
        title_size: match a.and_then(|a| a.title_size).unwrap_or_default() {
            TitleSize::Small => 0,
            TitleSize::Normal => 1,
            TitleSize::Large => 2,
        },
    }
}

pub(super) fn shadow_style_for(theme: &Theme) -> ShadowStyle {
    let mut shadow = match theme.mode {
        ThemeMode::Dark => ShadowStyle::DARK,
        ThemeMode::Light => ShadowStyle::LIGHT,
    };
    // The casting shape follows the window outline in every style.
    shadow.radius = theme.corner_radius;
    if theme.is_liquid_glass() {
        shadow.sigma = 12.0;
        shadow.offset_y = 5.0;
    }
    shadow
}

pub(super) fn tray_icon_image(size: i32, accent: [u8; 3], _dark: bool) -> Vec<u8> {
    // A rounded "fence" glyph: filled rounded square with two lighter bars.
    let mut bgra = vec![0u8; (size * size * 4) as usize];
    let r = size as f32 * 0.22;
    let (w, h) = (size as f32, size as f32);
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            // Rounded rect coverage (analytic-ish: distance to inner rect).
            let dx = (fx - w / 2.0).abs() - (w / 2.0 - r);
            let dy = (fy - h / 2.0).abs() - (h / 2.0 - r);
            let d = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() - r;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let bar = ((fy > h * 0.30 && fy < h * 0.42) || (fy > h * 0.58 && fy < h * 0.70))
                && fx > w * 0.22
                && fx < w * 0.78;
            let (cr, cg, cb) = if bar {
                (255, 255, 255)
            } else {
                (accent[0], accent[1], accent[2])
            };
            let a = (cov * 255.0) as u32;
            let i = ((y * size + x) * 4) as usize;
            bgra[i] = (cb as u32 * a / 255) as u8;
            bgra[i + 1] = (cg as u32 * a / 255) as u8;
            bgra[i + 2] = (cr as u32 * a / 255) as u8;
            bgra[i + 3] = a as u8;
        }
    }
    bgra
}

impl App {
    /// Wallpaper-only refresh: reuse a recent desktop's pixels and preserve icon/geometry
    /// caches. Failed reads must not advance the signature, so the next check can retry.
    ///
    /// Runs COM wallpaper query, WIC decode, and CPU backdrop blur off the UI thread so
    /// periodic polls and desktop-switch notifications never stall input or painting.
    pub(super) fn check_wallpaper(&mut self, reason: &str) {
        let current_gen = WALLPAPER_GEN.load(Ordering::Acquire);
        let (_, rx) = wallpaper_channel();
        let mut handled_current = false;
        if let Ok(guard) = rx.try_lock() {
            while let Ok(result) = guard.try_recv() {
                match result {
                    WallpaperJobResult::Unchanged { generation } => {
                        if generation == current_gen {
                            handled_current = true;
                        }
                    }
                    WallpaperJobResult::Failed {
                        generation,
                        reason,
                        error,
                    } => {
                        if generation == current_gen {
                            handled_current = true;
                            tracing::debug!(
                                reason,
                                %error,
                                "wallpaper not ready; retaining last backdrop"
                            );
                        }
                    }
                    WallpaperJobResult::SolidFallback {
                        generation,
                        signature,
                        elapsed_ms,
                        reason,
                    } => {
                        if generation != current_gen {
                            continue;
                        }
                        handled_current = true;
                        let backdrops = Rc::new(BackdropSets::default());
                        self.wallpaper_cache
                            .insert(signature.clone(), backdrops.clone());
                        self.wallpaper_sig = Some(signature);
                        *self.ctx.backdrops.borrow_mut() = backdrops.clone();
                        for window in self.fences.values() {
                            window.set_backdrops(backdrops.clone());
                        }
                        tracing::info!(
                            reason,
                            cache_hit = false,
                            elapsed_ms,
                            "wallpaper refreshed"
                        );
                    }
                    WallpaperJobResult::Updated {
                        generation,
                        signature,
                        backdrops,
                        elapsed_ms,
                        reason,
                    } => {
                        if generation != current_gen {
                            continue;
                        }
                        handled_current = true;
                        let (backdrops, cache_hit) = match self.wallpaper_cache.get(&signature) {
                            Some(cached) => (cached, true),
                            None => {
                                let backdrops = Rc::new(BackdropSets {
                                    acrylic: Rc::new(backdrops),
                                });
                                self.wallpaper_cache
                                    .insert(signature.clone(), backdrops.clone());
                                (backdrops, false)
                            }
                        };
                        self.wallpaper_sig = Some(signature);
                        *self.ctx.backdrops.borrow_mut() = backdrops.clone();
                        for window in self.fences.values() {
                            window.set_backdrops(backdrops.clone());
                        }
                        tracing::info!(reason, cache_hit, elapsed_ms, "wallpaper refreshed");
                    }
                }
            }
        }
        if handled_current {
            return;
        }
        if WALLPAPER_IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let theme = *self.ctx.theme.borrow();
        let override_path = self.wallpaper_override.clone();
        let expected_sig = self.wallpaper_sig.clone();
        let reason_owned = reason.to_owned();
        let hwnd_raw = self.control.hwnd().0 as isize;
        let (tx, _) = wallpaper_channel();
        let tx = tx.clone();

        let spawned = std::thread::Builder::new()
            .name("pecofence-wallpaper".into())
            .spawn(move || {
                let _in_flight = InFlightGuard;
                let _com = match pecofence_platform::com::MtaGuard::init() {
                    Ok(guard) => guard,
                    Err(error) => {
                        let _ = tx.send(WallpaperJobResult::Failed {
                            generation: current_gen,
                            reason: reason_owned,
                            error: error.to_string(),
                        });
                        return;
                    }
                };
                let Ok(snapshot) = wallpaper_snapshot(override_path.as_deref()) else {
                    let _ = tx.send(WallpaperJobResult::Unchanged {
                        generation: current_gen,
                    });
                    return;
                };
                let signature = snapshot.signature();
                if expected_sig.as_deref() == Some(signature.as_str()) {
                    let _ = tx.send(WallpaperJobResult::Unchanged {
                        generation: current_gen,
                    });
                    return;
                }
                let started = Instant::now();
                if pecofence_core::brand::var_os("PECOFENCE_SOLID").is_some() {
                    let _ = tx.send(WallpaperJobResult::SolidFallback {
                        generation: current_gen,
                        signature,
                        elapsed_ms: started.elapsed().as_millis(),
                        reason: reason_owned,
                    });
                    if current_gen == WALLPAPER_GEN.load(Ordering::Acquire) {
                        window::post_message(
                            pecofence_platform::HWND(hwnd_raw as *mut core::ffi::c_void),
                            WM_APP_WALLPAPER,
                            0,
                            0,
                        );
                    }
                    return;
                }
                match build_backdrops(&theme, &snapshot) {
                    Ok(backdrops) => {
                        if signature != snapshot.signature() {
                            let _ = tx.send(WallpaperJobResult::Failed {
                                generation: current_gen,
                                reason: reason_owned,
                                error: "wallpaper changed during decode".into(),
                            });
                            return;
                        }
                        let _ = tx.send(WallpaperJobResult::Updated {
                            generation: current_gen,
                            signature,
                            backdrops,
                            elapsed_ms: started.elapsed().as_millis(),
                            reason: reason_owned,
                        });
                        if current_gen == WALLPAPER_GEN.load(Ordering::Acquire) {
                            window::post_message(
                                pecofence_platform::HWND(hwnd_raw as *mut core::ffi::c_void),
                                WM_APP_WALLPAPER,
                                0,
                                0,
                            );
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(WallpaperJobResult::Failed {
                            generation: current_gen,
                            reason: reason_owned,
                            error: error.to_string(),
                        });
                    }
                }
            });
        if let Err(error) = spawned {
            WALLPAPER_IN_FLIGHT.store(false, Ordering::Release);
            tracing::warn!(reason, %error, "failed to spawn wallpaper worker thread");
        }
    }

    pub(super) fn on_system_settings_changed(&mut self) {
        self.refresh_language();
        // Timezone/locale changes share WM_SETTINGCHANGE with ordinary UI settings.
        self.panel_manager.borrow_mut().time_changed();
        self.ctx
            .motion
            .set_enabled(sysparams::client_area_animation());
        self.panel_manager
            .borrow()
            .set_animations(self.ctx.motion.enabled());
        self.ctx
            .behavior
            .wheel_lines
            .set(sysparams::wheel_scroll_lines());
        let text_scale = sysparams::text_scale_percent() as f32 / 100.0;
        let text_scale_changed = self.ctx.behavior.text_scale.replace(text_scale) != text_scale;
        let typography_changed = self.apply_fence_typography();
        // A clamped/unavailable icon-title font must not suppress plugin reflow.
        if text_scale_changed && !typography_changed {
            for window in self.fences.values() {
                window.redraw();
            }
        }
        // Widget spans are measured in icon cells, which grow with the label font; a
        // larger text size can also raise a widget's minimum span.
        if text_scale_changed || typography_changed {
            let widgets: Vec<ContainerId> = self
                .fences
                .keys()
                .copied()
                .filter(|&id| self.widget_grid(id).is_some())
                .collect();
            for id in widgets {
                self.apply_widget_grid(id);
            }
        }
        // Any broadcast that reaches us after the work area moved (taskbar, DPI, resolution
        // races) must re-layout, or every later set_fence_bounds normalizes against a stale
        // work area and the saved geometry drifts by the taskbar height.
        let fresh = work_areas();
        if fresh != self.state.work_areas {
            tracing::info!("work areas changed behind a settings broadcast; re-laying out");
            self.on_display_changed();
            return;
        }
        self.refresh_visuals(false);
    }

    /// Refresh the system icon-title font and scaled file-content roles together.
    /// Either change invalidates fitted labels and layout, including auto height.
    pub(super) fn apply_fence_typography(&mut self) -> bool {
        let content_changed = match self
            .ctx
            .chrome
            .set_text_scale(self.ctx.behavior.text_scale.get())
        {
            Ok(changed) => changed,
            Err(error) => {
                tracing::warn!(%error, "file content typography update failed");
                false
            }
        };
        let icon_changed = sysparams::icon_title_font().is_some_and(|font| {
            self.ctx
                .chrome
                .set_icon_title_font(
                    &font.family,
                    font.size_dip,
                    pecofence_render::FontWeight(font.weight.clamp(1, 1000) as u16),
                )
                .unwrap_or(false)
        });
        self.ctx.theme.borrow_mut().title_height = self.ctx.chrome.title_height();
        if !content_changed && !icon_changed {
            return false;
        }
        tracing::info!(content_changed, icon_changed, "file typography changed");
        let ids: Vec<ContainerId> = self.fences.keys().copied().collect();
        for id in ids {
            if let Some(w) = self.fences.get(&id) {
                w.on_typography_changed();
            }
            self.apply_auto_height(id);
        }
        true
    }

    pub(super) fn refresh_visuals(&mut self, force: bool) {
        let mode = self
            .theme_override
            .unwrap_or_else(|| pick_theme_mode(self.state.config.settings.theme, &Args::default()));
        let accent = systheme::accent_palette();
        let accent_changed = accent != self.accent;
        let style = self.state.config.settings.theme_style;
        let mut theme = theme_for(mode, style, accent.as_ref());
        theme.title_height = self.ctx.chrome.title_height();
        let old_theme = *self.ctx.theme.borrow();
        let style_changed = old_theme.is_liquid_glass() != theme.is_liquid_glass();
        let contrast_changed = old_theme.is_high_contrast() != theme.is_high_contrast()
            || (theme.is_high_contrast()
                && (old_theme.solid_fill != theme.solid_fill
                    || old_theme.text_primary != theme.text_primary));
        if mode == self.theme_mode
            && !style_changed
            && !accent_changed
            && !contrast_changed
            && !force
        {
            return;
        }
        let theme_changed = mode != self.theme_mode || style_changed || contrast_changed;
        // The wallpaper sets are accent-independent and expensive: rebuild them only for a
        // mode change (or a forced refresh), not for a Settings › Colours retint.
        let backdrops = if theme_changed || force {
            // Theme/DPI/layout changes invalidate cached material recipes, coordinates,
            // and any in-flight background wallpaper job.
            WALLPAPER_GEN.fetch_add(1, Ordering::AcqRel);
            self.wallpaper_cache.clear();
            match build_backdrop_sets(&theme, self.wallpaper_override.as_deref()) {
                Ok((backdrops, signature)) => {
                    self.wallpaper_cache
                        .insert(signature.clone(), backdrops.clone());
                    self.wallpaper_sig = Some(signature);
                    backdrops
                }
                Err(error) => {
                    tracing::warn!(%error, "backdrop refresh deferred until wallpaper is readable");
                    self.wallpaper_sig = None;
                    window::post_message(self.control.hwnd(), WM_APP_WALLPAPER, 0, 0);
                    self.ctx.backdrops.borrow().clone()
                }
            }
        } else {
            self.ctx.backdrops.borrow().clone()
        };
        self.theme_mode = mode;
        tray::set_menu_dark(mode == ThemeMode::Dark);
        self.accent = accent;
        *self.ctx.theme.borrow_mut() = theme;
        *self.ctx.backdrops.borrow_mut() = backdrops.clone();
        // Icon bitmaps are accent-independent: an accent-only change (Settings > Colours)
        // keeps them; a mode change or a forced refresh re-extracts them.
        if theme_changed || force {
            self.ctx.bitmaps.borrow_mut().clear();
        }
        let shadow = shadow_style_for(&theme);
        self.ctx.shadow_style.set(shadow);
        if let Some(h) = &self.settings {
            if theme_changed {
                h.set_theme(mode, theme.is_liquid_glass());
            }
            self.push_settings_state();
        }
        for w in self.fences.values() {
            w.set_theme(theme, backdrops.clone(), shadow);
        }
        tracing::info!(?mode, ?style, accent = ?accent.map(|a| a.accent), "theme refreshed");
    }

    /// Global icon tint / chameleon changed: flush the caches and let icons reload processed.
    pub(super) fn apply_icon_variant(&mut self) {
        let variant = icon_variant_for(&self.state.config.settings.icons);
        if self.ctx.icons.borrow_mut().set_variant(variant) {
            self.ctx.bitmaps.borrow_mut().clear();
            for w in self.fences.values() {
                w.drop_icons();
            }
        }
    }
}

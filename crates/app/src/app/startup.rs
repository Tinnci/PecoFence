//! Application bootstrap: render stack, control window, desktop anchor, built-in panels,
//! watchers, and initial workspace reconciliation.

use super::peek::PeekOverlay;
#[cfg(feature = "test-script")]
use super::testscript::{self, TIMER_TEST};
use super::visuals::{
    backdrop_mode_for, build_backdrop_sets, icon_variant_for, pick_theme_mode, shadow_style_for,
    theme_for, tray_icon_image,
};
use super::wallpaper_refresh::BackdropCache;
use super::{
    App, AppCell, FrameRun, PanelManager, TIMER_DESKTOP_ID, TIMER_EXIT, TIMER_HOUSEKEEPING,
    TIMER_WALLPAPER_POLL, TRAY_ID, control_window, work_areas,
};
use crate::anchor::{self, DesktopAnchor, ShowDesktopBehavior, ZMode};
use crate::cli::Args;
use crate::commands::{
    Command, CommandQueue, DesktopCmd, FenceCmd, SettingsCmd, WM_APP_FRAME, WM_APP_FS_CHANGED,
    WM_APP_SHELL_CHANGED, WM_APP_TRAY, WM_APP_WALLPAPER,
};
use crate::fence_window::{BackdropSets, Behavior, FenceContext};
use crate::icons::IconCache;
use crate::shadow::ShadowWindow;
use crate::state::AppState;
use pecofence_core::persistence::Writer;
use pecofence_core::{ShowDesktopSetting, ZOrderSetting};
use pecofence_platform::frameclock::FrameClock;
use pecofence_platform::shell;
use pecofence_platform::shell_notify::ShellChangeWatch;
use pecofence_platform::sysparams;
use pecofence_platform::tray::{self, TrayIcon};
use pecofence_platform::watcher::{DirWatcher, FsEvent};
use pecofence_platform::window::{self, ClassOptions, WindowBuilder, WindowClass, style};
use pecofence_platform::{HWND, desktop, monitors, theme as systheme, wallpaper};
use pecofence_render::fence_chrome::FenceChrome;
use pecofence_render::motion::Motion;
use pecofence_render::{BitmapCache, RenderStack, ThemeMode};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use windows_core::Result;

#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct StartupPhases {
    pub composition_ms: f64,
    pub config_load_ms: f64,
    pub backdrops_ms: f64,
    pub anchor_ms: f64,
    pub sync_windows_ms: f64,
    pub total_ms: f64,
}

static STARTUP_PHASES: OnceLock<StartupPhases> = OnceLock::new();

pub(in crate::app) fn startup_phases_snapshot() -> Option<StartupPhases> {
    STARTUP_PHASES.get().copied()
}

fn register_builtin_panels(panel_manager: &Rc<RefCell<PanelManager>>) -> Result<()> {
    let mut pm = panel_manager.borrow_mut();
    let map_err = |error: pecofence_plugin_api::Error| {
        windows_core::Error::new(
            windows_core::HRESULT(0x80004005u32 as i32),
            error.to_string(),
        )
    };
    pm.register_provider(Rc::new(pecofence_plugin_spm::SpmPlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_spm::board::BoardPlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_spm::ci_watch::CiWatchPlugin))
        .expect("register CI watch provider");
    pm.register_provider(Rc::new(pecofence_plugin_spm::planning::PlanningPlugin))
        .expect("register planning provider");
    pm.register_provider(Rc::new(pecofence_plugin_spm::issues::IssuesPlugin))
        .expect("register issue provider");
    pm.register_provider(Rc::new(pecofence_plugin_widgets::ClockPlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_widgets::CalendarPlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_widgets::TodoPlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_widgets::NotePlugin))
        .map_err(map_err)?;
    pm.register_provider(Rc::new(pecofence_plugin_widgets::DiagramPlugin))
        .map_err(map_err)?;
    Ok(())
}

fn start_watchers(
    control_hwnd: HWND,
    fs_pending: &Arc<Mutex<Vec<FsEvent>>>,
) -> (Vec<DirWatcher>, Option<ShellChangeWatch>) {
    let mut watchers = Vec::new();
    for dir in [shell::user_desktop(), shell::public_desktop()]
        .into_iter()
        .flatten()
    {
        let pending = fs_pending.clone();
        let raw_hwnd = control_hwnd.0 as isize;
        match DirWatcher::start(&dir, move |events| {
            if let Ok(mut p) = pending.lock() {
                p.extend(events);
            }
            window::post_message(
                HWND(raw_hwnd as *mut core::ffi::c_void),
                WM_APP_FS_CHANGED,
                0,
                0,
            );
        }) {
            Ok(w) => watchers.push(w),
            Err(e) => tracing::warn!(dir = %dir.display(), error = %e, "watcher failed"),
        }
    }

    let shell_watch = ShellChangeWatch::register_desktop(control_hwnd, WM_APP_SHELL_CHANGED)
        .map_err(|e| tracing::warn!(error = %e, "shell change notifications unavailable"))
        .ok();
    (watchers, shell_watch)
}

impl App {
    /// Creates everything and returns the shared cell the control window drives.
    pub fn create(
        args: Args,
        reactor_context: crate::reactor_host::ReactorBridge,
        exit_target: Rc<Cell<Option<HWND>>>,
    ) -> Result<AppCell> {
        let startup_started = Instant::now();
        let cell: AppCell = Rc::new(RefCell::new(None));

        let phase_started = Instant::now();
        let stack = Rc::new(RenderStack::new()?);
        let composition_ms = phase_started.elapsed().as_secs_f64() * 1000.0;
        tracing::info!(
            queue = stack.queue_path,
            warp = stack.is_warp,
            "composition stack ready"
        );

        let areas = work_areas();
        for w in &areas {
            tracing::info!(name = %w.device_path, dpi = w.dpi, work = ?(w.left, w.top, w.right, w.bottom), "monitor");
        }
        let phase_started = Instant::now();
        let state = AppState::load(areas, args.portable, args.config_dir.as_deref());
        let config_load_ms = phase_started.elapsed().as_secs_f64() * 1000.0;
        tracing::info!(path = %state.config_path().display(), first_run = state.first_run, fences = state.fences().len(), "config loaded");
        if let Some(p) = &state.recovered_from {
            tracing::warn!(from = %p.display(), "config recovered from backup");
        }

        let theme_mode = pick_theme_mode(state.config.settings.theme, &args);
        let menu_renderer = super::menus::modern_menu::install(&reactor_context, theme_mode);
        let accent = systheme::accent_palette();
        let theme = theme_for(
            theme_mode,
            state.config.settings.theme_style,
            accent.as_ref(),
        );
        let phase_started = Instant::now();
        let (backdrops, wallpaper_sig) =
            match build_backdrop_sets(&theme, args.wallpaper_override.as_deref()) {
                Ok((backdrops, signature)) => (backdrops, Some(signature)),
                Err(error) => {
                    tracing::warn!(%error, "wallpaper unavailable at startup; solid backdrop");
                    (Rc::new(BackdropSets::default()), None)
                }
            };
        let backdrops_ms = phase_started.elapsed().as_secs_f64() * 1000.0;

        let queue = CommandQueue::new();

        // Control window: timers, tray callbacks, command pump.
        let control_class = WindowClass::register(
            pecofence_shell_contract::CONTROL_CLASS,
            ClassOptions::default(),
        )?;
        let control_handler = control_window::build_control_handler(cell.clone(), queue.clone(), {
            let reactor = reactor_context.clone();
            move || reactor.exit()
        });
        let control_title = pecofence_shell_contract::control_title(
            pecofence_core::brand::var("PECOFENCE_INSTANCE")
                .ok()
                .as_deref(),
        );
        let control = WindowBuilder::new(&control_class)
            .title(&control_title)
            .style(style::POPUP)
            .ex_style(style::EX_TOOLWINDOW | style::EX_NOACTIVATE)
            .bounds(0, 0, 0, 0)
            .create(control_handler)?;
        exit_target.set(Some(control.hwnd()));
        queue.attach(&control);
        std::mem::forget(control_class); // class lives for the process

        // Desktop anchor (z-order, show desktop, quick hide, icon hiding).
        let phase_started = Instant::now();
        let sentinel_class = anchor::register_sentinel_class()?;
        let zmode = match state.config.settings.zorder {
            ZOrderSetting::InsertAboveHost => ZMode::InsertAboveHost,
            ZOrderSetting::HwndBottom => ZMode::HwndBottom,
        };
        let behavior = match state.config.settings.show_desktop {
            ShowDesktopSetting::KeepVisible => ShowDesktopBehavior::KeepVisible,
            ShowDesktopSetting::HideWithDesktop => ShowDesktopBehavior::HideWithDesktop,
        };
        let anchor_cell = DesktopAnchor::create(
            zmode,
            behavior,
            state.config.settings.quick_hide.enabled,
            &sentinel_class,
        )?;
        let anchor_ms = phase_started.elapsed().as_secs_f64() * 1000.0;
        std::mem::forget(sentinel_class);
        if let Some(a) = anchor_cell.borrow_mut().as_mut() {
            let q = queue.clone();
            a.on_marquee = Some(Box::new(move |rect| {
                q.push(Command::Fence(FenceCmd::NewFenceRect(rect)))
            }));
        }

        let motion = Rc::new(Motion::new(&stack)?);
        motion.set_enabled(sysparams::client_area_animation());
        let frames = {
            // HWND is not Send; the clock thread only ever posts to it.
            let control_hwnd = control.hwnd().0 as isize;
            Rc::new(FrameClock::start(move || {
                window::post_message(
                    HWND(control_hwnd as *mut core::ffi::c_void),
                    WM_APP_FRAME,
                    0,
                    0,
                );
            }))
        };
        let panel_manager = Rc::new(RefCell::new(PanelManager::new(control.hwnd())));
        panel_manager.borrow().set_animations(motion.enabled());
        register_builtin_panels(&panel_manager)?;

        let text_scale = sysparams::text_scale_percent() as f32 / 100.0;
        let icon_font = sysparams::icon_title_font();
        let chrome = Rc::new(FenceChrome::with_typography(
            text_scale,
            icon_font.as_ref().map(|f| {
                (
                    f.family.as_str(),
                    f.size_dip,
                    pecofence_render::FontWeight(f.weight.clamp(1, 1000) as u16),
                )
            }),
        )?);
        let mut theme = theme;
        theme.title_height = chrome.title_height();
        let ctx = Rc::new(FenceContext {
            stack: stack.clone(),
            motion,
            frames,
            class: WindowClass::register(
                anchor::FENCE_CLASS,
                ClassOptions {
                    double_clicks: true,
                    background: None,
                },
            )?,
            chrome,
            theme: RefCell::new(theme),
            backdrops: RefCell::new(backdrops),
            anchor: anchor_cell.clone(),
            taskbar_created: desktop::taskbar_created_message(),
            icons: Rc::new(RefCell::new({
                let mut c = IconCache::new(control.hwnd());
                c.set_variant(icon_variant_for(&state.config.settings.icons));
                c
            })),
            bitmaps: Rc::new(RefCell::new(BitmapCache::new())),
            queue: queue.clone(),
            shadow_class: ShadowWindow::register_class()?,
            shadow_style: std::cell::Cell::new(shadow_style_for(&theme)),
            behavior: Rc::new(Behavior {
                floating: std::cell::Cell::new(false),
                hover_peek: std::cell::Cell::new(state.config.settings.roll_up.hover_peek),
                snapping: std::cell::Cell::new(state.config.settings.snapping.enabled),
                backdrop: std::cell::Cell::new(backdrop_mode_for(state.config.settings.backdrop)),
                click_to_expand: std::cell::Cell::new(
                    state.config.settings.roll_up.click_to_expand,
                ),
                title_on_hover: std::cell::Cell::new(state.config.settings.roll_up.title_on_hover),
                hide_inactive_scrollbar: std::cell::Cell::new(
                    state.config.settings.roll_up.hide_inactive_scrollbar,
                ),
                wheel_lines: std::cell::Cell::new(sysparams::wheel_scroll_lines()),
                text_scale: std::cell::Cell::new(text_scale),
                widget_paper_style: std::cell::Cell::new(state.config.settings.widget_paper_style),
                widget_paper_brightness: std::cell::Cell::new(
                    state.config.settings.widget_paper_brightness,
                ),
            }),
            panel_host: Rc::new(super::panel_manager::PanelHostBridge(panel_manager.clone())),
        });

        // Tray (the glyph uses the same accent token as the selection).
        let tray_px = (16.0 * (monitors::system_dpi().max(96) as f32 / 96.0)).round() as i32;
        let tray = tray::icon_from_bgra(
            tray_px,
            tray_px,
            &tray_icon_image(tray_px, theme.accent_rgb8(), theme_mode == ThemeMode::Dark),
        )
        .and_then(|icon| TrayIcon::add(control.hwnd(), TRAY_ID, WM_APP_TRAY, icon, "PecoFence"))
        .map_err(|e| tracing::warn!(error = %e, "tray icon failed"))
        .ok();

        let fs_pending: Arc<Mutex<Vec<FsEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let (watchers, shell_watch) = start_watchers(control.hwnd(), &fs_pending);

        let peek_class = PeekOverlay::register_class()?;
        let writer = Writer::new(
            state
                .config_path()
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
        );

        let holiday_updates = super::holiday_updates::Updater::start(
            pecofence_plugin_widgets::holidays::shared_cache_directory().unwrap_or_else(|| {
                state
                    .config_path()
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join("holiday-cache")
            }),
            control.hwnd(),
            !args.is_test_script()
                && pecofence_core::brand::var_os("PECOFENCE_HOLIDAY_OFFLINE").is_none(),
        );
        let mut app = App {
            shell_port: Arc::new(pecofence_platform::ports::WindowsShell),
            clipboard_port: Arc::new(pecofence_platform::ports::WindowsClipboard),
            _holiday_updates: holiday_updates,
            state,
            writer,
            persistence: Default::default(),
            save_notice: None,
            portal_reader: Default::default(),
            ctx,
            fences: HashMap::new(),
            panel_mounts: HashMap::new(),
            anchor: anchor_cell,
            control,
            queue,
            tray,
            _watchers: watchers,
            _shell_watch: shell_watch,
            portal_watchers: HashMap::new(),
            fs_pending,
            fileops_done: Arc::new(Mutex::new(Vec::new())),
            settings: None,
            settings_session: Default::default(),
            settings_dispatching: Rc::new(Cell::new(false)),
            reactor_context,
            _menu_renderer: menu_renderer,
            theme_mode,
            accent,
            wallpaper_override: args.wallpaper_override.clone(),
            pending_routes: Vec::new(),
            frame_prev: None,
            frame_run: FrameRun::default(),
            no_hide_icons: args.no_hide_icons,
            launch_portable: args.portable,
            launch_config_dir: args.config_dir.clone(),
            theme_override: if args.light {
                Some(ThemeMode::Light)
            } else if args.dark {
                Some(ThemeMode::Dark)
            } else {
                None
            },
            peek_class,
            peek: None,
            peek_ended_at: None,
            tray_activated_at: None,
            dying: Vec::new(),
            #[cfg(feature = "test-script")]
            test: None,
            peek_hotkey: None,
            peek_hotkey_wanted: None,
            ci_snapshot: Default::default(),
            ci_failures: Default::default(),
            ci_last_failure: None,
            ci_hotkey: None,
            desktop_unavailable: false,
            idle_rules_checked: None,
            cut_items: HashSet::new(),
            cut_clip_seq: 0,
            wallpaper_sig,
            wallpaper_cache: BackdropCache::default(),
            panel_manager,
            pending_panel_updates: HashMap::new(),
        };
        if let Some(signature) = app.wallpaper_sig.clone() {
            app.wallpaper_cache
                .insert(signature, app.ctx.backdrops.borrow().clone());
        }
        // Watch both wallpaper settings and virtual-desktop state; either signal starts a
        // bounded burst of fast reads, because the image may arrive after the notification.
        {
            let control_hwnd = app.control.hwnd().0 as isize;
            if let Err(e) = wallpaper::watch_changes(move || {
                window::post_message(
                    HWND(control_hwnd as *mut core::ffi::c_void),
                    WM_APP_WALLPAPER,
                    0,
                    0,
                );
            }) {
                tracing::warn!(error = %e, "wallpaper registry watcher failed; polling only");
            }
        }
        app.sync_peek_hotkey();
        app.start_ci_monitor();
        app.sync_ci_hotkey();
        if let Some(a) = app.anchor.borrow_mut().as_mut() {
            let q = app.queue.clone();
            a.on_peek_interrupted = Some(Box::new(move || {
                q.push(Command::Desktop(DesktopCmd::EndPeek))
            }));
            let control_hwnd = app.control.hwnd().0 as isize;
            a.on_foreground_changed = Some(Box::new(move || {
                window::post_message(
                    HWND(control_hwnd as *mut core::ffi::c_void),
                    WM_APP_WALLPAPER,
                    1,
                    0,
                );
            }));
        }

        // Desktop folder moved since last run? Re-point the item records before syncing, or
        // every item would be orphaned and re-routed by the rules.
        if app.state.save_allowed
            && let Some(desk) = shell::user_desktop()
        {
            let n = app.state.migrate_desktop_path(&desk);
            if n > 0 {
                tracing::info!(count = n, to = %desk.display(), "desktop folder moved; records migrated");
                if let Some(t) = &app.tray {
                    t.show_info(
                        "PecoFence",
                        &pecofence_core::i18n::format(
                            "检测到桌面文件夹已移动，已迁移 {0} 个项目的记录。",
                            &[n.to_string()],
                        ),
                        false,
                    );
                }
            }
        }
        // Initial desktop sync + windows.
        let phase_started = Instant::now();
        if app.state.save_allowed {
            if app.state.first_run {
                app.state.reflow_initial_defaults(
                    app.ctx.behavior.text_scale.get(),
                    app.ctx.chrome.label_line_h(),
                );
            }
            app.sync_desktop_if_available("startup");
            app.sync_fence_windows();
        }
        let sync_windows_ms = phase_started.elapsed().as_secs_f64() * 1000.0;
        if app.state.save_allowed
            && let Some(folder) = args.portal.as_deref()
        {
            let (cx, cy) = app
                .state
                .work_areas
                .first()
                .map(|w| ((w.left + w.right) / 2, (w.top + w.bottom) / 2))
                .unwrap_or((400, 300));
            app.create_portal(PathBuf::from(folder), cx, cy, None);
        }
        if let Some(a) = app.anchor.borrow_mut().as_mut() {
            a.reanchor("startup");
            a.reconcile_visibility(&[]);
        }
        if let Some(a) = app.anchor.borrow_mut().as_mut() {
            a.reanchor("after show");
            tracing::debug!(
                "z-order after show:
{}",
                a.zorder_report(false)
            );
            if a.stale_marker_present() {
                tracing::warn!(
                    "stale icons-hidden marker found: previous run did not restore icons"
                );
                if let Some(t) = &app.tray {
                    t.show_info(
                        "PecoFence",
                        pecofence_core::i18n::text(
                            "检测到上次未正常退出，已接管桌面图标的隐藏状态。",
                        ),
                        true,
                    );
                }
            }
            if app.state.save_allowed
                && app.state.config.settings.hide_real_icons
                && !app.no_hide_icons
            {
                // At logon Explorer's desktop may not be ready yet: retried from the anchor's
                // periodic check; housekeeping resets the setting if it never succeeds.
                a.request_hide_desktop_icons();
            }
        }
        // Portable/development runs do not change login startup. Normal releases
        // adopt the renamed entry while keeping an existing working PecoFence copy.
        if app.state.save_allowed && !args.portable {
            if let Err(error) = pecofence_platform::autostart::reconcile_product(
                app.state.config.settings.autostart,
                cfg!(debug_assertions),
                args.config_dir.as_deref(),
            ) {
                tracing::warn!(%error, "autostart reconciliation failed");
            }
        }
        app.request_save();
        window::set_coalescable_timer(app.control.hwnd(), TIMER_HOUSEKEEPING, 60_000, 5_000);
        window::set_coalescable_timer(app.control.hwnd(), TIMER_WALLPAPER_POLL, 5_000, 500);
        window::set_coalescable_timer(app.control.hwnd(), TIMER_DESKTOP_ID, 3_000, 250);
        // Close the gap between the startup snapshot and installing the registry watchers.
        window::post_message(app.control.hwnd(), WM_APP_WALLPAPER, 0, 0);

        if args.open_settings || !app.state.save_allowed {
            app.queue.push(Command::Settings(SettingsCmd::OpenSettings));
        }
        if let Some(action) = args.shell_action {
            app.queue
                .push(Command::Desktop(DesktopCmd::ShellAction(action)));
        }
        #[cfg(feature = "test-script")]
        if let Some(path) = args.test_script.as_deref() {
            app.test = testscript::TestScript::load(path);
            if app.test.is_some() {
                tracing::info!(target: "pecofence::test", path, "test script loaded");
                window::set_timer(app.control.hwnd(), TIMER_TEST, 50);
            }
        }
        if args.dump_stats {
            match pecofence_platform::memstats::MemoryStats::current() {
                Ok(m) => tracing::info!("startup memory: {}", m.summary()),
                Err(e) => tracing::warn!(error = %e, "memstats failed"),
            }
        }
        if let Some(ms) = args.exit_after_ms {
            window::set_timer(app.control.hwnd(), TIMER_EXIT, ms.max(1));
        }
        let phases = StartupPhases {
            composition_ms,
            config_load_ms,
            backdrops_ms,
            anchor_ms,
            sync_windows_ms,
            total_ms: startup_started.elapsed().as_secs_f64() * 1000.0,
        };
        let _ = STARTUP_PHASES.set(phases);
        tracing::info!(
            composition_ms = %format_args!("{:.1}", phases.composition_ms),
            config_load_ms = %format_args!("{:.1}", phases.config_load_ms),
            backdrops_ms = %format_args!("{:.1}", phases.backdrops_ms),
            anchor_ms = %format_args!("{:.1}", phases.anchor_ms),
            sync_windows_ms = %format_args!("{:.1}", phases.sync_windows_ms),
            total_ms = %format_args!("{:.1}", phases.total_ms),
            "startup.phases"
        );
        *cell.borrow_mut() = Some(app);
        Ok(cell)
    }
}

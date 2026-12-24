//! PecoFence — open-source Fences-style desktop organizer for Windows 11.
// GUI subsystem: no console window when launched from Explorer. Logs go to a file (see
// `logging::init`); stderr is still used when a console is attached (e.g. `cargo run`).
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod anchor;
mod app;
mod cli;
mod commands;
mod fence_window;
mod icons;
mod layout;
mod lifecycle;
mod logging;
mod reactor_host;
mod rename;
mod shadow;
use pecofence_spm_transport as spm_transport;
mod state;

use pecofence_platform::window;
use pecofence_shell_contract::ShellCommand;
use windows_core::Result;

fn try_deliver_shell_action(action: ShellCommand) -> bool {
    match window::send_shell_action(action) {
        window::ShellDelivery::Delivered => true,
        window::ShellDelivery::Uncertain => {
            eprintln!(
                "warning: shell action delivery timed out or was rejected; avoiding duplicate execution"
            );
            true
        }
        window::ShellDelivery::NoInstance => false,
    }
}

fn main() -> Result<()> {
    if let Some(result) = cli::try_run_early_command() {
        return result;
    }
    let args = cli::parse_args();
    let instance_name = pecofence_core::brand::var("PECOFENCE_INSTANCE").ok();
    let main_instance = instance_name
        .as_deref()
        .is_none_or(|name| name.trim().is_empty());

    if let Some(action) = args.shell_action
        && main_instance
        && try_deliver_shell_action(action)
    {
        return Ok(());
    }

    window::set_process_dpi_awareness_v2();

    // `PECOFENCE_INSTANCE=<name>` runs a second, independent instance (developer testing with
    // `--portable`); the default name keeps one PecoFence per session.
    let [current_name, legacy_name] =
        pecofence_core::brand::instance_mutex_names(instance_name.as_deref());
    let Some(_instance) = window::SingleInstance::acquire(&current_name) else {
        if let Some(action) = args.shell_action
            && main_instance
        {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if try_deliver_shell_action(action) {
                    return Ok(());
                }
            }
        }
        eprintln!("warning: another PecoFence instance is running; exiting");
        return Ok(());
    };
    let Some(_legacy_instance) = window::SingleInstance::acquire(&legacy_name) else {
        eprintln!("warning: a pre-rename instance is running; exit it before starting PecoFence");
        return Ok(());
    };
    // Only the instance that holds the lock owns the log and the session record: a second
    // launch (a Start-menu click while running) must not truncate or overwrite them.
    let log_guard = logging::init();
    logging::install_panic_hook();
    if let Some(dir) = lifecycle::local_dir() {
        let instance =
            pecofence_core::brand::var("PECOFENCE_INSTANCE").unwrap_or_else(|_| "main".into());
        pecofence_platform::crashlog::install(dir, instance.trim());
    }
    let config_dir = args
        .config_dir
        .clone()
        .unwrap_or_else(|| state::config_dir(args.portable));
    lifecycle::start(&config_dir, &anchor::icon_marker_path());

    // WinUI's Application root owns the STA pump while keeping the app alive with zero
    // Settings windows (`keep_alive(true)`); native HWNDs, timers and commands run on it too.
    let startup_error = std::rc::Rc::new(std::cell::RefCell::new(None));
    let run_result = windows_reactor::App::run_application::<reactor_host::PecoApplication>(
        reactor_host::PecoApplicationInput {
            args: std::cell::RefCell::new(Some(args)),
            startup_error: std::rc::Rc::clone(&startup_error),
        },
    );
    let (result, exit_kind) = match startup_error.borrow_mut().take() {
        Some(error) => (Err(error), pecofence_core::session::ExitKind::StartupError),
        None => (run_result, pecofence_core::session::ExitKind::FatalError),
    };
    if let Err(error) = &result {
        tracing::error!(%error, ?exit_kind, "PecoFence ended with an error");
        lifecycle::note_error(exit_kind, error.to_string());
    }
    log_guard.flush();
    lifecycle::finish();
    result
}

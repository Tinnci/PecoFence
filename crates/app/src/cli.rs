//! Command-line argument parsing and early-exit subcommands (`--validate-workspace`, `--probe-spm`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use pecofence_platform::window;
use pecofence_shell_contract::{ShellAction, ShellCommand};
use windows_core::Result;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub light: bool,
    pub dark: bool,
    pub wallpaper_override: Option<String>,
    pub portable: bool,
    pub config_dir: Option<PathBuf>,
    pub no_hide_icons: bool,
    pub exit_after_ms: Option<u32>,
    pub dump_stats: bool,
    pub open_settings: bool,
    pub shell_action: Option<ShellCommand>,
    /// `--portal <folder>`: create (or reveal) a folder-portal fence for this folder at start.
    pub portal: Option<String>,
    /// `--test-script <file>`: drive the app from a script (see `testscript.rs`).
    #[cfg(feature = "test-script")]
    pub test_script: Option<String>,
}

impl Args {
    pub(crate) fn is_test_script(&self) -> bool {
        #[cfg(feature = "test-script")]
        {
            self.test_script.is_some()
        }
        #[cfg(not(feature = "test-script"))]
        {
            false
        }
    }
}

/// Handles one-shot CLI subcommands that exit immediately without acquiring the single-instance
/// mutex or starting the GUI. Returns `None` when normal startup should proceed.
pub fn try_run_early_command() -> Option<Result<()>> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().as_deref() == Some(OsStr::new("--validate-workspace")) {
        return Some(validate_workspace(arguments.next().as_deref()));
    }
    if std::env::args().any(|arg| arg == "--probe-spm") {
        return Some(probe_spm());
    }
    None
}

fn validate_workspace(path: Option<&OsStr>) -> Result<()> {
    let path = path.ok_or_else(|| {
        windows_core::Error::new(
            windows_core::HRESULT(0x80070057u32 as i32),
            "workspace path required",
        )
    })?;
    pecofence_core::ConfigStore::parse_file(Path::new(path))
        .map(|_| ())
        .map_err(|error| {
            windows_core::Error::new(windows_core::HRESULT(0x80070057u32 as i32), error)
        })
}

fn probe_spm() -> Result<()> {
    let to_win_err = |error: std::io::Error| {
        windows_core::Error::new(
            windows_core::HRESULT(0x80004005u32 as i32),
            error.to_string(),
        )
    };
    let identity = spm_contracts::EndpointIdentity {
        user_sid: pecofence_platform::named_pipe::current_user_sid().map_err(to_win_err)?,
        windows_session_id: pecofence_platform::named_pipe::current_windows_session_id()
            .map_err(to_win_err)?,
        instance: pecofence_core::brand::var("PECOFENCE_INSTANCE").ok(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(to_win_err)?;
    runtime
        .block_on(crate::spm_transport::probe(&identity))
        .map_err(to_win_err)
}

pub fn parse_args() -> Args {
    parse_from(std::env::args().skip(1))
}

pub fn parse_from<I, S>(iter: I) -> Args
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    parse_from_with_cursor(iter, || {
        let point = window::cursor_pos();
        (point.x, point.y)
    })
}

fn parse_from_with_cursor<I, S, F>(iter: I, cursor_pos: F) -> Args
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
    F: FnOnce() -> (i32, i32),
{
    let args: Vec<String> = iter.into_iter().map(Into::into).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| -> Option<String> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let shell_action = value("--shell-command")
        .and_then(|name| ShellAction::from_cli_name(&name))
        .map(|action| {
            let point = value("--shell-x")
                .and_then(|x| x.parse::<i32>().ok())
                .zip(value("--shell-y").and_then(|y| y.parse::<i32>().ok()))
                .unwrap_or_else(cursor_pos);
            ShellCommand::new(action, point.0, point.1)
        });
    Args {
        light: has("--light"),
        dark: has("--dark"),
        wallpaper_override: value("--wallpaper"),
        portable: has("--portable"),
        config_dir: value("--config-dir").map(PathBuf::from),
        no_hide_icons: has("--no-hide-icons"),
        exit_after_ms: value("--exit-after").and_then(|v| v.parse().ok()),
        dump_stats: has("--dump-stats"),
        open_settings: has("--open-settings"),
        shell_action,
        portal: value("--portal"),
        #[cfg(feature = "test-script")]
        test_script: value("--test-script"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_args_produce_defaults() {
        assert_eq!(parse_from(std::iter::empty::<&str>()), Args::default());
    }

    #[test]
    fn parses_flags_and_values() {
        let parsed = parse_from([
            "--light",
            "--portable",
            "--no-hide-icons",
            "--dump-stats",
            "--open-settings",
            "--wallpaper",
            "C:\\wall.jpg",
            "--config-dir",
            "C:\\cfg",
            "--exit-after",
            "1500",
            "--portal",
            "C:\\Users\\demo\\Docs",
        ]);
        assert!(parsed.light);
        assert!(!parsed.dark);
        assert!(parsed.portable);
        assert!(parsed.no_hide_icons);
        assert!(parsed.dump_stats);
        assert!(parsed.open_settings);
        assert_eq!(parsed.wallpaper_override.as_deref(), Some("C:\\wall.jpg"));
        assert_eq!(parsed.config_dir, Some(PathBuf::from("C:\\cfg")));
        assert_eq!(parsed.exit_after_ms, Some(1500));
        assert_eq!(parsed.portal.as_deref(), Some("C:\\Users\\demo\\Docs"));
        assert_eq!(parsed.shell_action, None);
    }

    #[test]
    fn parses_shell_command_with_explicit_coordinates() {
        let parsed = parse_from([
            "--shell-command",
            "new-fence",
            "--shell-x",
            "-120",
            "--shell-y",
            "340",
        ]);
        assert_eq!(
            parsed.shell_action,
            Some(ShellCommand::new(ShellAction::NewFence, -120, 340))
        );
    }

    #[test]
    fn shell_command_falls_back_to_cursor_when_coordinates_missing_or_invalid() {
        let parsed =
            parse_from_with_cursor(["--shell-command", "settings", "--shell-x", "bad"], || {
                (42, 84)
            });
        assert_eq!(
            parsed.shell_action,
            Some(ShellCommand::new(ShellAction::OpenSettings, 42, 84))
        );
    }

    #[test]
    fn ignores_unknown_shell_command_and_invalid_exit_after() {
        let parsed = parse_from([
            "--shell-command",
            "unknown-action",
            "--exit-after",
            "not-a-number",
        ]);
        assert_eq!(parsed.shell_action, None);
        assert_eq!(parsed.exit_after_ms, None);
    }
}

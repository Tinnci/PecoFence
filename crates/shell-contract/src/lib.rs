//! Small, stable command contract shared by the Explorer COM DLL and PecoFence.

pub const CONTROL_CLASS: &str = "PecoFence.Control";
pub const CONTROL_TITLE_MAIN: &str = "PecoFence.Control.main";
/// WM_APP + 14: asks the running app to save and exit, exactly like the tray's Exit. Posted to
/// the control window (by `pecofence-cli quit` and the portable updater); never forces.
pub const WM_APP_QUIT_REQUEST: u32 = 0x800e;
/// WM_APP + 15; keep in sync with the control window's message range.
pub const WM_APP_SHELL_COMMAND: u32 = 0x800f;
/// WM_APP + 16; carries signed 32-bit screen coordinates in LPARAM.
pub const WM_APP_SHELL_COMMAND_AT: u32 = 0x8010;
/// WM_APP + 17; carries a `LogLevel` id (1..=5) or `0` to reload a module filter from disk.
pub const WM_APP_LOG_LEVEL: u32 = 0x8011;
/// WM_APP + 18; asks the running app to dump a live diagnostic snapshot JSON next to session.json.
pub const WM_APP_DIAGNOSE: u32 = 0x8012;

/// File name under `%LOCALAPPDATA%\PecoFence\` holding an optional `EnvFilter` reload directive.
pub fn log_filter_file_name(instance: Option<&str>) -> String {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("log-filter.{name}.txt"),
        None => "log-filter.txt".to_string(),
    }
}

/// File name under `%LOCALAPPDATA%\PecoFence\` where `WM_APP_DIAGNOSE` writes its JSON snapshot.
pub fn diagnose_file_name(instance: Option<&str>) -> String {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("diagnose.{name}.json"),
        None => "diagnose.json".to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum LogLevel {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
    Trace = 5,
}

impl LogLevel {
    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::Error),
            2 => Some(Self::Warn),
            3 => Some(Self::Info),
            4 => Some(Self::Debug),
            5 => Some(Self::Trace),
            _ => None,
        }
    }

    pub const fn cli_name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    pub fn from_cli_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }
}

/// The control window title of the main instance or of a named test instance
/// (`PECOFENCE_INSTANCE`).
pub fn control_title(instance: Option<&str>) -> String {
    match instance.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("PecoFence.Control.{name}"),
        None => CONTROL_TITLE_MAIN.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ShellAction {
    NewFence = 1,
    NewTodo = 2,
    OpenSettings = 3,
    NewNote = 4,
}

impl ShellAction {
    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::NewFence),
            2 => Some(Self::NewTodo),
            3 => Some(Self::OpenSettings),
            4 => Some(Self::NewNote),
            _ => None,
        }
    }

    pub const fn cli_name(self) -> &'static str {
        match self {
            Self::NewFence => "new-fence",
            Self::NewTodo => "new-todo",
            Self::OpenSettings => "settings",
            Self::NewNote => "new-note",
        }
    }

    pub fn from_cli_name(name: &str) -> Option<Self> {
        match name {
            "new-fence" => Some(Self::NewFence),
            "new-todo" => Some(Self::NewTodo),
            "settings" => Some(Self::OpenSettings),
            "new-note" => Some(Self::NewNote),
            _ => None,
        }
    }
}

/// A fixed Explorer action and the pointer position captured when it was invoked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellCommand {
    pub action: ShellAction,
    pub x: i32,
    pub y: i32,
}

impl ShellCommand {
    pub const fn new(action: ShellAction, x: i32, y: i32) -> Self {
        Self { action, x, y }
    }

    /// Lossless on the x64 Windows target, including monitors left/above the primary.
    pub const fn point_lparam(self) -> isize {
        (((self.y as u32 as u64) << 32) | self.x as u32 as u64) as isize
    }

    pub const fn from_wire(action_id: usize, lparam: isize) -> Option<Self> {
        if action_id > u32::MAX as usize {
            return None;
        }
        match ShellAction::from_id(action_id as u32) {
            Some(action) => Some(Self::new(
                action,
                lparam as u32 as i32,
                ((lparam as u64) >> 32) as u32 as i32,
            )),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_and_wire_values_round_trip() {
        for id in 1..=4 {
            let action = ShellAction::from_id(id).unwrap();
            assert_eq!(ShellAction::from_cli_name(action.cli_name()), Some(action));
        }
        assert_eq!(ShellAction::from_id(0), None);
        assert_eq!(ShellAction::from_id(5), None);
        assert_eq!(ShellAction::from_cli_name("quit"), None);
    }

    #[test]
    fn screen_position_round_trips_full_signed_range() {
        for (x, y) in [(0, 0), (-1920, 1440), (7680, -2160), (i32::MIN, i32::MAX)] {
            let command = ShellCommand::new(ShellAction::NewTodo, x, y);
            assert_eq!(
                ShellCommand::from_wire(command.action as usize, command.point_lparam()),
                Some(command)
            );
        }
        assert_eq!(ShellCommand::from_wire(0, 0), None);
        assert_eq!(ShellCommand::from_wire(usize::MAX, 0), None);
    }

    #[test]
    fn log_level_round_trips() {
        for id in 1..=5 {
            let level = LogLevel::from_id(id).unwrap();
            assert_eq!(LogLevel::from_cli_name(level.cli_name()), Some(level));
        }
        assert_eq!(LogLevel::from_cli_name("WARNING"), Some(LogLevel::Warn));
        assert_eq!(LogLevel::from_id(0), None);
        assert_eq!(LogLevel::from_cli_name("verbose"), None);
    }
}

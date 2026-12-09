use super::*;
use crate::commands::SettingsCmd;

fn sample_input() -> ComponentInput {
    ComponentInput {
        activation: Uuid::new_v4(),
        shared: Rc::new(HostShared {
            alive: Cell::new(true),
            retired: Cell::new(false),
            hwnd: Cell::new(None),
            sender: RefCell::new(None),
            deferred: RefCell::new(VecDeque::new()),
        }),
        mode: ThemeMode::Light,
        liquid_glass: false,
        queue: CommandQueue::new(),
    }
}

fn sample_projection() -> SettingsView {
    let settings = pecofence_core::Settings {
        autostart: false,
        ..Default::default()
    };
    SettingsView {
        ci_hotkey_status: String::new(),
        stamp: DocumentStamp {
            workspace: Uuid::new_v4(),
            revision: 1,
        },
        settings,
        writable: true,
        saving: false,
        closing: false,
        dirty: false,
        committed_revision: Some(1),
        save_issue: None,
        load_issue: None,
        recovered_from: None,
        desktop_icons_hidden: Some(true),
        rules: pecofence_core::rules::RuleSet::default(),
        contents: Vec::new(),
        snapshots: Vec::new(),
        backups: Vec::new(),
        monitors: Vec::new(),
        version: "0.0.7",
        config_path: std::path::PathBuf::from("workspace.v2.json"),
        memory_mb: None,
        item_count: 0,
    }
}

#[test]
fn wide_initial_mount_uses_explicit_left_pane_mode() {
    let input = sample_input();
    let mut comp = SettingsComponent::new(&input);
    assert!(comp.pane_open);
    assert_eq!(comp.open_pane_length(), 280.0);
    assert_eq!(
        comp.pane_display_mode(),
        NavigationViewPaneDisplayMode::Left,
        "initial wide mount must use explicit Left to avoid WinUI Auto 0-width desync"
    );

    // Collapsing switches to LeftCompact (48px, no 280px blank gap).
    comp.pane_open = false;
    comp.pane_override = Some(false);
    assert_eq!(comp.open_pane_length(), 48.0);
    assert_eq!(
        comp.pane_display_mode(),
        NavigationViewPaneDisplayMode::LeftCompact
    );

    // Re-expanding returns to explicit Left (280px).
    comp.pane_open = true;
    comp.pane_override = Some(true);
    assert_eq!(comp.open_pane_length(), 280.0);
    assert_eq!(
        comp.pane_display_mode(),
        NavigationViewPaneDisplayMode::Left
    );
}

#[test]
fn narrow_window_falls_back_to_adaptive_auto_when_not_overridden() {
    let input = sample_input();
    let mut comp = SettingsComponent::new(&input);
    comp.placement = Some(WindowPlacement {
        x: 0,
        y: 0,
        width: 800,
        height: 700,
        maximized: false,
    });
    assert_eq!(
        comp.pane_display_mode(),
        NavigationViewPaneDisplayMode::Auto
    );

    comp.placement = Some(WindowPlacement {
        x: 0,
        y: 0,
        width: 1096,
        height: 819,
        maximized: false,
    });
    assert_eq!(
        comp.pane_display_mode(),
        NavigationViewPaneDisplayMode::Left
    );
}

#[test]
fn projection_updates_and_optimistic_overlay_apply_cleanly() {
    let input = sample_input();
    let mut comp = SettingsComponent::new(&input);
    let client = Uuid::new_v4();
    let view = sample_projection();
    comp.update_projection(client, view.clone());
    assert_eq!(comp.client, Some(client));
    assert!(comp.projected_view().is_some());
    assert!(!comp.projected_view().unwrap().settings.autostart);

    // Accepted optimistic change overlays onto the projected view.
    comp.accepted.push(Accepted {
        stamp: view.stamp,
        command: SettingsCommand::SetSetting {
            change: SettingChange::Autostart(true),
        },
    });
    assert!(comp.projected_view().unwrap().settings.autostart);
}

#[test]
fn drop_emits_settings_closed_once() {
    let input = sample_input();
    let queue = input.queue.clone();
    {
        let _comp = SettingsComponent::new(&input);
    }
    let drained = queue.drain();
    assert_eq!(drained.len(), 1);
    assert!(matches!(
        drained[0],
        Command::Settings(SettingsCmd::SettingsClosed { .. })
    ));
}

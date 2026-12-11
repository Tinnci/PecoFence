//! WinUI MenuFlyout rendering for application-owned menus.
//! The narrow modal bridge retains existing command scopes; callbacks never borrow App.

use crate::reactor_host::ReactorBridge;
use pecofence_platform::{tray, window};
use pecofence_render::ThemeMode;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use windows_core::Result;
use windows_reactor::{AppMenuOptions, Callback, Key, Menu, MenuItem, ScreenPoint, WindowTheme};

fn project(
    entries: &[tray::MenuEntry],
    prefix: &str,
    commands: &mut HashMap<Key, u32>,
) -> Vec<MenuItem> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let key = Key::from(format!("{prefix}/{index}"));
            match entry {
                tray::MenuEntry::Item {
                    id,
                    label,
                    checked,
                    disabled,
                } => {
                    commands.insert(key.clone(), *id);
                    let mut item = if *disabled {
                        MenuItem::disabled(key, label.as_str())
                    } else {
                        MenuItem::item(key, label.as_str())
                    };
                    if let Some(checked) = checked {
                        item = item.checked(*checked);
                    }
                    item
                }
                tray::MenuEntry::Separator => MenuItem::separator(key),
                tray::MenuEntry::Submenu { label, entries } => MenuItem::submenu(
                    key,
                    label.as_str(),
                    project(entries, &format!("{prefix}/{index}"), commands),
                ),
            }
        })
        .collect()
}

/// Contrast resources belong to WinUI/Windows, independently of the saved
/// light/dark preference used by ordinary application-owned menus.
fn menu_theme(dark: bool, contrast: bool) -> WindowTheme {
    if contrast {
        WindowTheme::System
    } else if dark {
        WindowTheme::Dark
    } else {
        WindowTheme::Light
    }
}

fn show(
    context: &ReactorBridge,
    entries: &[tray::MenuEntry],
    x: i32,
    y: i32,
    above: bool,
) -> Result<u32> {
    let mut commands = HashMap::new();
    let items = project(entries, "menu", &mut commands);
    let chosen = Rc::new(Cell::new(0));
    let closed = Rc::new(Cell::new(false));
    let selection = Rc::clone(&chosen);
    let completion = Rc::clone(&closed);
    let menu = Menu::new(items, move |key| {
        if let Some(id) = commands.get(&key) {
            selection.set(*id);
        }
    });
    context.show_menu_at_with_options(
        ScreenPoint { x, y },
        menu,
        AppMenuOptions {
            above_anchor: above,
            theme: menu_theme(
                tray::menu_dark(),
                pecofence_platform::theme::contrast_colors().is_some(),
            ),
            on_closed: Some(Callback::new(move |()| completion.set(true))),
        },
    )?;
    if !window::pump_until(&closed) {
        return Ok(0);
    }
    tracing::debug!(command = chosen.get(), "WinUI application menu completed");
    Ok(chosen.get())
}

pub(crate) fn install(context: &ReactorBridge, mode: ThemeMode) -> tray::MenuRendererGuard {
    tray::set_menu_dark(mode == ThemeMode::Dark);
    let context = context.clone();
    tray::install_menu_renderer(move |entries, x, y, above| {
        let result = show(&context, entries, x, y, above);
        if let Err(error) = &result {
            tracing::warn!(%error, "WinUI application menu failed");
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_contrast_policy_takes_precedence_over_the_app_menu_preference() {
        for dark in [false, true] {
            assert_eq!(menu_theme(dark, true), WindowTheme::System);
        }
        assert_eq!(menu_theme(false, false), WindowTheme::Light);
        assert_eq!(menu_theme(true, false), WindowTheme::Dark);
    }

    #[test]
    fn nested_projection_keeps_distinct_keys_and_original_command_ids() {
        let entries = [
            tray::MenuEntry::Item {
                id: 7,
                label: "Open\tEnter".into(),
                checked: None,
                disabled: true,
            },
            tray::MenuEntry::Submenu {
                label: "View".into(),
                entries: vec![tray::MenuEntry::Item {
                    id: 7,
                    label: "Checked".into(),
                    checked: Some(false),
                    disabled: false,
                }],
            },
        ];
        let mut commands = HashMap::new();
        let menu = project(&entries, "root", &mut commands);
        assert_eq!(commands.len(), 2);
        assert!(commands.values().all(|id| *id == 7));
        assert!(matches!(
            &menu[0],
            MenuItem::Item {
                enabled: false,
                checked: None,
                ..
            }
        ));
        let MenuItem::Submenu { items, .. } = &menu[1] else {
            panic!("missing submenu")
        };
        assert!(matches!(
            &items[0],
            MenuItem::Item {
                checked: Some(false),
                ..
            }
        ));
    }

    #[test]
    #[ignore = "opens isolated WinUI menus; run scripts/tests/test-modern-menu.ps1 with staged runtime"]
    fn live_menu_selection_submenu_and_cancellation() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use windows_reactor::{
            Application, ApplicationContext, ApplicationView, ApplicationViewContext,
        };

        struct MenuTourApp {
            completed: Arc<AtomicBool>,
        }
        enum TourMsg {
            Run,
            Menu {
                position: ScreenPoint,
                menu: Menu,
                options: AppMenuOptions,
            },
            Exit,
        }
        impl Application for MenuTourApp {
            type Input = Arc<AtomicBool>;
            type Message = TourMsg;
            fn create(input: &Self::Input, context: &ApplicationContext<Self>) -> Self {
                _ = context.sender().send(TourMsg::Run);
                Self {
                    completed: Arc::clone(input),
                }
            }
            fn update(&mut self, message: Self::Message, context: &ApplicationContext<Self>) {
                match message {
                    TourMsg::Run => {
                        let sender = context.sender();
                        let _renderer = tray::install_menu_renderer(move |entries, x, y, above| {
                            let mut commands = HashMap::new();
                            let items = project(entries, "menu", &mut commands);
                            let chosen = Rc::new(Cell::new(0));
                            let closed = Rc::new(Cell::new(false));
                            let selection = Rc::clone(&chosen);
                            let completion = Rc::clone(&closed);
                            let menu = Menu::new(items, move |key| {
                                if let Some(id) = commands.get(&key) {
                                    selection.set(*id);
                                }
                            });
                            _ = sender.send(TourMsg::Menu {
                                position: ScreenPoint { x, y },
                                menu,
                                options: AppMenuOptions {
                                    above_anchor: above,
                                    theme: menu_theme(tray::menu_dark(), false),
                                    on_closed: Some(Callback::new(move |()| completion.set(true))),
                                },
                            });
                            if !window::pump_until(&closed) {
                                return Ok(0);
                            }
                            Ok(chosen.get())
                        });
                        for (phase, expected) in [("Dark", 11), ("Light", 22), ("Cancel", 0)] {
                            tray::set_menu_dark(phase == "Dark");
                            let menu = tray::PopupMenu::new();
                            menu.check_item(11, &format!("Peco {phase} toggle"), true, false)
                                .item(99, "Peco disabled", false, true)
                                .separator();
                            let sub = tray::PopupMenu::new();
                            sub.item(22, "Peco nested command\tCtrl+N", false, false);
                            menu.submenu("Peco submenu", sub);
                            eprintln!("Opening Peco {phase}");
                            let actual = menu.show_context(Default::default(), 500, 350);
                            assert_eq!(actual, expected, "{phase} menu mismatch");
                        }
                        self.completed.store(true, Ordering::SeqCst);
                        _ = context.sender().send(TourMsg::Exit);
                    }
                    TourMsg::Menu {
                        position,
                        menu,
                        options,
                    } => context.show_menu_at_with_options(position, menu, options),
                    TourMsg::Exit => context.exit(),
                }
            }
            fn view(
                &self,
                _input: &Self::Input,
                _context: &ApplicationViewContext<Self>,
            ) -> ApplicationView {
                ApplicationView::new().keep_alive(true)
            }
        }

        let completed = Arc::new(AtomicBool::new(false));
        windows_reactor::App::run_application::<MenuTourApp>(Arc::clone(&completed)).unwrap();
        assert!(
            completed.load(Ordering::SeqCst),
            "menu tour did not complete"
        );
    }
}

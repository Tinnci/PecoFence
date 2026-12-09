//! Bridges PecoFence's Win32 desktop lifetime into `windows-reactor` 0.101's declarative
//! `Application` root.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use pecofence_platform::com::OleGuard;
use pecofence_platform::window;
use windows_core::Result;
use windows_reactor::{
    AppMenuOptions, Application, ApplicationContext, ApplicationView, ApplicationViewContext,
    LocalSender, Menu, ScreenPoint,
};

use crate::app::{self, AppCell, Args};
use crate::settings_host::{ComponentInput as SettingsInput, SettingsComponent};
#[cfg(debug_assertions)]
use crate::workspace_spike::{Input as SpikeInput, Spike};

/// Commands sent from PecoFence's Win32/tray handlers to the `windows-reactor` Application root.
pub(crate) enum ReactorCommand {
    OpenSettings(SettingsInput),
    #[cfg(debug_assertions)]
    OpenSpike(SpikeInput),
    ShowMenu {
        position: ScreenPoint,
        menu: Menu,
        options: AppMenuOptions,
    },
    Exit,
}

/// Cloneable handle held by `App` and `modern_menu` to open WinUI windows, show transient
/// `MenuFlyout` popups, or request clean WinUI application shutdown.
#[derive(Clone)]
pub(crate) struct ReactorBridge {
    sender: LocalSender<ReactorCommand>,
}

impl ReactorBridge {
    pub(crate) fn open_settings(&self, input: SettingsInput) -> Result<()> {
        if self.sender.send(ReactorCommand::OpenSettings(input)) {
            Ok(())
        } else {
            Err(windows_core::Error::new(
                windows_core::HRESULT(-2147467259), // E_FAIL
                "WinUI application host is closed",
            ))
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn open_spike(&self, input: SpikeInput) -> Result<()> {
        if self.sender.send(ReactorCommand::OpenSpike(input)) {
            Ok(())
        } else {
            Err(windows_core::Error::new(
                windows_core::HRESULT(-2147467259),
                "WinUI application host is closed",
            ))
        }
    }

    pub(crate) fn show_menu_at_with_options(
        &self,
        position: ScreenPoint,
        menu: Menu,
        options: AppMenuOptions,
    ) -> Result<()> {
        if self.sender.send(ReactorCommand::ShowMenu {
            position,
            menu,
            options,
        }) {
            Ok(())
        } else {
            Err(windows_core::Error::new(
                windows_core::HRESULT(-2147467259),
                "WinUI application host is closed",
            ))
        }
    }

    pub(crate) fn exit(&self) -> Result<()> {
        if self.sender.send(ReactorCommand::Exit) {
            Ok(())
        } else {
            Err(windows_core::Error::new(
                windows_core::HRESULT(-2147467259),
                "WinUI application host is closed",
            ))
        }
    }
}

/// Input passed once to `App::run_application::<PecoApplication>`.
pub(crate) struct PecoApplicationInput {
    pub(crate) args: RefCell<Option<Args>>,
    pub(crate) startup_error: Rc<RefCell<Option<windows_core::Error>>>,
}

/// WinUI owns the STA pump; this resource owns the native desktop application and guarantees
/// native windows/COM objects retire before OLE is uninitialized.
struct NativeLifetime {
    cell: AppCell,
    exit_target: Rc<Cell<Option<pecofence_platform::HWND>>>,
    _ole: OleGuard,
}

impl Drop for NativeLifetime {
    fn drop(&mut self) {
        let application = self.cell.borrow_mut().take();
        if let Some(mut application) = application {
            application.shutdown();
        }
    }
}

pub(crate) struct PecoApplication {
    lifetime: Option<NativeLifetime>,
    settings_input: Option<SettingsInput>,
    #[cfg(debug_assertions)]
    spike_input: Option<SpikeInput>,
}

impl Application for PecoApplication {
    type Input = PecoApplicationInput;
    type Message = ReactorCommand;

    fn create(input: &Self::Input, context: &ApplicationContext<Self>) -> Self {
        let bridge = ReactorBridge {
            sender: context.sender(),
        };
        let exit_target = Rc::new(Cell::new(None));
        let args = input
            .args
            .borrow_mut()
            .take()
            .expect("PecoApplication::create called once");
        match (|| -> Result<NativeLifetime> {
            let ole = OleGuard::init()?;
            let cell = app::App::create(args, bridge, Rc::clone(&exit_target))?;
            Ok(NativeLifetime {
                cell,
                exit_target,
                _ole: ole,
            })
        })() {
            Ok(lifetime) => Self {
                lifetime: Some(lifetime),
                settings_input: None,
                #[cfg(debug_assertions)]
                spike_input: None,
            },
            Err(error) => {
                *input.startup_error.borrow_mut() = Some(error);
                context.exit();
                Self {
                    lifetime: None,
                    settings_input: None,
                    #[cfg(debug_assertions)]
                    spike_input: None,
                }
            }
        }
    }

    fn update(&mut self, message: Self::Message, context: &ApplicationContext<Self>) {
        match message {
            ReactorCommand::OpenSettings(input) => {
                self.settings_input = Some(input);
                context.show_window("settings");
            }
            #[cfg(debug_assertions)]
            ReactorCommand::OpenSpike(input) => {
                self.spike_input = Some(input);
                context.show_window("spike");
            }
            ReactorCommand::ShowMenu {
                position,
                menu,
                options,
            } => {
                context.show_menu_at_with_options(position, menu, options);
            }
            ReactorCommand::Exit => {
                let Some(lifetime) = &self.lifetime else {
                    context.exit();
                    return;
                };
                let Ok(guard) = lifetime.cell.try_borrow_mut() else {
                    // Dispatcher callbacks can run in a nested file-dialog pump.
                    // Do not exit synchronously under an outer native App borrow.
                    if let Some(hwnd) = lifetime.exit_target.get() {
                        window::set_timer(hwnd, app::TIMER_REACTOR_EXIT, 16);
                    }
                    return;
                };
                let running = guard.is_some();
                drop(guard);
                if running {
                    tracing::info!("exit.dispatch_callback");
                    context.exit();
                    tracing::info!("exit.dispatch_accepted");
                }
            }
        }
    }

    fn view(
        &self,
        _input: &Self::Input,
        _context: &ApplicationViewContext<Self>,
    ) -> ApplicationView {
        let mut view = ApplicationView::new().keep_alive(self.lifetime.is_some());
        if let Some(input) = &self.settings_input {
            view = view.window::<SettingsComponent>("settings", input.clone());
        }
        #[cfg(debug_assertions)]
        if let Some(input) = &self.spike_input {
            view = view.window::<Spike>("spike", input.clone());
        }
        view
    }
}

use crate::view::SettingsView;
use pecofence_core::settings_protocol::{
    Action, ContainerChange, ContentChange, DocumentStamp, Receipt, Request, SettingChange,
};
use pecofence_core::{ContainerId, ContentId, RuleId};
use pecofence_platform::HWND;
use pecofence_render::ThemeMode;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use uuid::Uuid;
use windows_core::Result;
use windows_reactor::{
    ContentDialogResult, Icon, LocalSender, NavigationViewDisplayMode, WindowPlacement,
};

pub(crate) const MAX_REQUESTS: usize = 64;
pub(crate) const MAX_SEQUENCE: u64 = 9_007_199_254_740_991;

pub(crate) fn set_selected<T: PartialEq>(selection: &mut Vec<T>, item: T, checked: bool) {
    if checked && !selection.contains(&item) {
        selection.push(item);
    } else if !checked {
        selection.retain(|value| *value != item);
    }
}

pub(crate) fn tr(source: &'static str) -> String {
    pecofence_core::i18n::text(source).to_owned()
}

/// Events emitted by the Settings UI back to the host application.
#[derive(Clone, Debug)]
pub enum SettingsEvent {
    Request { source: Uuid, request: Box<Request> },
    Closed { source: Uuid },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContentKey {
    pub(crate) content: ContentId,
    pub(crate) container: ContainerId,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    General,
    Widgets,
    Content,
    Rules,
    Layout,
    About,
}

impl Page {
    pub(crate) fn all() -> [Self; 6] {
        [
            Self::General,
            Self::Widgets,
            Self::Content,
            Self::Rules,
            Self::Layout,
            Self::About,
        ]
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Widgets => "小组件外观",
            Self::Content => "内容与窗口",
            Self::Rules => "整理规则",
            Self::Layout => "布局与备份",
            Self::About => "关于与诊断",
        }
    }

    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Widgets => "widgets",
            Self::Content => "content",
            Self::Rules => "rules",
            Self::Layout => "layout",
            Self::About => "about",
        }
    }

    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        Self::all().into_iter().find(|page| page.tag() == tag)
    }

    pub(crate) fn icon(self) -> Icon {
        // Segoe Fluent Icons, supplied by WinUI's native FontIcon source.
        Icon::font(match self {
            Self::General => "\u{E713}",
            Self::Widgets => "\u{E790}",
            Self::Content => "\u{E71D}",
            Self::Rules => "\u{E71C}",
            Self::Layout => "\u{E74E}",
            Self::About => "\u{E946}",
        })
    }
}

pub(crate) struct HostShared {
    pub(crate) alive: Cell<bool>,
    pub(crate) retired: Cell<bool>,
    pub(crate) hwnd: Cell<Option<HWND>>,
    pub(crate) sender: RefCell<Option<LocalSender<Message>>>,
    pub(crate) deferred: RefCell<VecDeque<Message>>,
}

pub struct ComponentInput {
    pub(crate) activation: Uuid,
    pub(crate) shared: Rc<HostShared>,
    pub(crate) mode: ThemeMode,
    pub(crate) liquid_glass: bool,
    pub(crate) on_event: Rc<dyn Fn(SettingsEvent)>,
}

impl Clone for ComponentInput {
    fn clone(&self) -> Self {
        Self {
            activation: self.activation,
            shared: Rc::clone(&self.shared),
            mode: self.mode,
            liquid_glass: self.liquid_glass,
            on_event: Rc::clone(&self.on_event),
        }
    }
}

impl PartialEq for ComponentInput {
    fn eq(&self, other: &Self) -> bool {
        self.activation == other.activation
    }
}

#[derive(Clone)]
pub enum Message {
    HostUpdate(Uuid, Box<SettingsView>),
    HostDecision(Receipt),
    HostNotice(String, bool),
    HostTheme(ThemeMode, bool),
    LanguageChanged,
    ShowContent(ContentId),
    Summary(DocumentStamp, usize),
    SetIcons((i32, Vec<u8>), (i32, Vec<u8>)),
    NativeHandle(usize),
    WindowPlacement(WindowPlacement),
    Activate,
    Close,
    SelectPage(Option<Rc<str>>),
    TogglePane,
    PaneOpenChanged(bool),
    NavigationModeChanged(NavigationViewDisplayMode),
    Setting(SettingChange),
    IconTint(Option<[u8; 3]>),
    SelectContent(Option<usize>),
    ContentText(String),
    ApplyTitle,
    RetryTitle,
    DiscardTitle,
    Content(ContentKey, ContentChange),
    Container(ContentKey, ContainerChange),
    Opacity(ContentKey, Option<f64>),
    ContainerToggle(ContentKey, ContainerField, bool),
    TitleColorText(ContentKey, String),
    ApplyTitleColor(ContentKey),
    RetryTitleColor(ContentKey),
    DiscardTitleColor(ContentKey),
    KeepUpdated(bool),
    DefaultTarget(Option<usize>),
    RuleEnabled(RuleId, bool),
    RuleMove(RuleId, Option<RuleId>),
    RuleDelete(RuleId),
    RuleEdit(RuleId),
    RuleNew,
    RuleName(String),
    RuleTarget(Option<usize>),
    RuleEnabledDraft(bool),
    ConditionKind(usize),
    ConditionText(String),
    ConditionOperation(usize),
    ConditionType(pecofence_core::rules::TypeCategory, bool),
    ConditionWeekday(u8, bool),
    ConditionOrigin(usize),
    ConditionMinimum(String),
    ConditionMaximum(String),
    ConditionFrom(String),
    ConditionTo(String),
    ConditionIdle(String),
    AddCondition,
    EditCondition(Uuid),
    RemoveCondition(Uuid),
    SaveRule,
    CancelRule,
    RetryRule,
    DiscardRule,
    SnapshotName(String),
    MonitorFirst(Option<usize>),
    MonitorSecond(Option<usize>),
    AskAction(Action),
    DialogClosed(Uuid, ContentDialogResult),
    RunAction(Action),
}

#[derive(Clone, Copy)]
pub enum ContainerField {
    AutoHeight,
    Locked,
    ExcludeFromQuickHide,
    PortalNavigate,
    PortalTitleIcon,
}

/// Handle for one Settings activation. The HWND stays unavailable until Reactor reports the
/// component's native window through `ComponentContext::run_window`.
pub struct SettingsHost {
    source: Uuid,
    shared: Rc<HostShared>,
}

impl SettingsHost {
    pub fn open(
        open_window: impl FnOnce(ComponentInput) -> Result<()>,
        mode: ThemeMode,
        liquid_glass: bool,
        on_event: Rc<dyn Fn(SettingsEvent)>,
    ) -> Result<Self> {
        let source = Uuid::new_v4();
        let shared = Rc::new(HostShared {
            alive: Cell::new(true),
            retired: Cell::new(false),
            hwnd: Cell::new(None),
            sender: RefCell::new(None),
            deferred: RefCell::new(VecDeque::new()),
        });
        open_window(ComponentInput {
            activation: source,
            shared: Rc::clone(&shared),
            mode,
            liquid_glass,
            on_event,
        })?;
        Ok(Self { source, shared })
    }

    pub fn source(&self) -> Uuid {
        self.source
    }

    pub fn hwnd(&self) -> Option<HWND> {
        self.shared.hwnd.get()
    }

    pub fn is_alive(&self) -> bool {
        self.shared.alive.get() && !self.shared.retired.get()
    }

    pub fn activate(&self) {
        self.send(Message::Activate);
    }

    pub fn set_icons(&mut self, small: (i32, Vec<u8>), big: (i32, Vec<u8>)) {
        self.send(Message::SetIcons(small, big));
    }

    pub fn set_theme(&self, mode: ThemeMode, liquid_glass: bool) {
        self.send(Message::HostTheme(mode, liquid_glass));
    }

    pub fn update_language(&self) {
        self.send(Message::LanguageChanged);
    }

    pub fn update(&self, client: Uuid, view: SettingsView) {
        self.send(Message::HostUpdate(client, Box::new(view)));
    }

    pub fn decision(&self, receipt: Receipt) {
        self.send(Message::HostDecision(receipt));
    }

    pub fn notify(&self, text: &str, error: bool) {
        self.send(Message::HostNotice(text.to_owned(), error));
    }

    pub fn show_content(&self, id: ContentId) {
        self.send(Message::ShowContent(id));
    }

    pub fn summary(&self, stamp: DocumentStamp, item_count: usize) {
        self.send(Message::Summary(stamp, item_count));
    }

    fn send(&self, message: Message) {
        if !self.is_alive() {
            return;
        }
        if let Some(sender) = self.shared.sender.borrow().as_ref() {
            _ = sender.send(message);
        } else {
            let mut deferred = self.shared.deferred.borrow_mut();
            if matches!(&message, Message::HostUpdate(_, _)) {
                deferred.retain(|message| !matches!(message, Message::HostUpdate(_, _)));
            }
            if matches!(&message, Message::HostTheme(_, _)) {
                deferred.retain(|message| !matches!(message, Message::HostTheme(_, _)));
            }
            if deferred.len() < MAX_REQUESTS + 8 {
                deferred.push_back(message);
            }
        }
    }
}

use crate::{
    ComponentInput, ContentKey, ContentOptions, HostShared, Message, Page, SettingsEvent,
    SettingsView, action_confirmation_text, apply_command, confirmation_label, pages, rule_editor,
    tr,
};
use pecofence_core::ContentId;
use pecofence_core::rules::Target;
use pecofence_core::settings_protocol::{DocumentStamp, Request, RuleChange, SettingsCommand};
use pecofence_platform::{tray::OwnedIcon, window};
use pecofence_render::ThemeMode;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use uuid::Uuid;
use windows_reactor::{
    Component, ComponentContext, ContentDialog, ContentDialogExt, Grid, GridLength, NavigationView,
    NavigationViewBackButtonVisible, NavigationViewDisplayMode, NavigationViewItem,
    NavigationViewPaneDisplayMode, SystemBackdrop, TitleBar, View, ViewContext, WindowConstraints,
    WindowHandle, WindowPlacement, WindowTheme, WindowVisuals, keyed,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestKind {
    Immediate,
    RuleDraft(Uuid, Uuid),
    TextDraft(TextField, ContentKey, Uuid),
    Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextField {
    Title,
    TitleColor,
}

pub(crate) struct Pending {
    pub(crate) request: Request,
    pub(crate) kind: RequestKind,
}

pub(crate) struct Accepted {
    pub(crate) stamp: DocumentStamp,
    pub(crate) command: SettingsCommand,
}

pub(crate) struct TextDraft {
    pub(crate) value: String,
    pub(crate) base: DocumentStamp,
    pub(crate) generation: Uuid,
    pub(crate) needs_review: bool,
    pub(crate) submitted: Option<DocumentStamp>,
}

pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) error: bool,
}

pub(crate) struct Confirmation {
    pub(crate) token: Uuid,
    pub(crate) source: Uuid,
    pub(crate) client: Uuid,
    pub(crate) base: DocumentStamp,
    pub(crate) command: SettingsCommand,
}

pub struct SettingsComponent {
    pub(crate) source: Uuid,
    pub(crate) shared: Rc<HostShared>,
    pub(crate) on_event: Rc<dyn Fn(SettingsEvent)>,
    pub(crate) mode: ThemeMode,
    pub(crate) liquid_glass: bool,
    pub(crate) page: Page,
    pub(crate) pane_open: bool,
    /// None uses adaptive defaults; a user close persists until the hamburger reopens it.
    /// The user's hamburger choice for the inline (expanded) pane.
    pub(crate) pane_override: Option<bool>,
    /// An overlay pane opened by hand in compact or minimal mode. Kept apart from
    /// `pane_override`: WinUI closes an overlay on its own when the mode changes, so an
    /// expanded-mode "open" must not carry into overlay modes (the next click then closed
    /// a pane that was already shut).
    pub(crate) overlay_open: bool,
    pub(crate) navigation_mode: NavigationViewDisplayMode,
    pub(crate) view: Option<SettingsView>,
    pub(crate) client: Option<Uuid>,
    pub(crate) selected_content: Option<ContentKey>,
    pub(crate) pending_content: Option<ContentId>,
    pub(crate) title_drafts: HashMap<ContentKey, TextDraft>,
    pub(crate) title_color_drafts: HashMap<ContentKey, TextDraft>,
    pub(crate) rule_draft: Option<rule_editor::Draft>,
    pub(crate) inflight: Option<Pending>,
    pub(crate) pending: VecDeque<Pending>,
    pub(crate) next_sequence: u64,
    pub(crate) accepted: Vec<Accepted>,
    pub(crate) notice: Option<Notice>,
    pub(crate) confirm_action: Option<Confirmation>,
    pub(crate) snapshot_name: String,
    pub(crate) monitor_first: Option<String>,
    pub(crate) monitor_second: Option<String>,
    pub(crate) item_summary: Option<(DocumentStamp, usize)>,
    pub(crate) icons: Vec<OwnedIcon>,
    pub(crate) pending_icons: Option<((i32, Vec<u8>), (i32, Vec<u8>))>,
    pub(crate) placement: Option<WindowPlacement>,
}

impl Component for SettingsComponent {
    type Input = ComponentInput;
    type Message = Message;

    fn create(input: &ComponentInput, context: &ComponentContext<Self>) -> Self {
        *input.shared.sender.borrow_mut() = Some(context.sender());
        for message in std::mem::take(&mut *input.shared.deferred.borrow_mut()) {
            _ = context.sender().send(message);
        }
        _ = context
            .run_window(|window: WindowHandle<'_>| Message::NativeHandle(window.as_raw() as usize));
        Self::new(input)
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        self.handle_message(message, context);
    }

    fn view(&self, _input: &ComponentInput, context: &mut ViewContext<Self>) -> View {
        context.window_visuals(
            WindowVisuals::new()
                .client_size(1080.0, 780.0)
                .constraints(WindowConstraints {
                    min_width: Some(680.0),
                    min_height: Some(520.0),
                    max_width: None,
                    max_height: None,
                })
                .backdrop(if self.liquid_glass {
                    SystemBackdrop::Acrylic
                } else {
                    SystemBackdrop::Mica
                })
                .theme(match self.mode {
                    ThemeMode::Light => WindowTheme::Light,
                    ThemeMode::Dark => WindowTheme::Dark,
                }),
        );
        context.on_window_placement(context.callback(Message::WindowPlacement));
        let content = self.render(context);
        let title = tr("PecoFence 设置");
        context.window_title(title.clone());
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                TitleBar::new()
                    .title(title)
                    .icon(Page::General.icon())
                    .is_back_button_visible(false)
                    .is_pane_toggle_button_visible(true)
                    // A capture-free mapping keeps the native listener identity stable so
                    // background renders cannot retire a queued hamburger click.
                    .on_pane_toggle_requested(context.callback(|()| Message::TogglePane)),
                windows_reactor::Border::new().grid_row(1).content(content),
            ))
            .into()
    }
}

impl Drop for SettingsComponent {
    fn drop(&mut self) {
        if self.shared.retired.replace(true) {
            return;
        }
        self.shared.alive.set(false);
        self.shared.hwnd.set(None);
        *self.shared.sender.borrow_mut() = None;
        (self.on_event)(SettingsEvent::Closed {
            source: self.source,
        });
    }
}

impl SettingsComponent {
    pub(crate) fn new(input: &ComponentInput) -> Self {
        Self {
            source: input.activation,
            shared: Rc::clone(&input.shared),
            on_event: Rc::clone(&input.on_event),
            mode: input.mode,
            liquid_glass: input.liquid_glass,
            page: Page::General,
            pane_open: true,
            pane_override: None,
            overlay_open: false,
            navigation_mode: NavigationViewDisplayMode::Expanded,
            view: None,
            client: None,
            selected_content: None,
            pending_content: None,
            title_drafts: HashMap::new(),
            title_color_drafts: HashMap::new(),
            rule_draft: None,
            inflight: None,
            pending: VecDeque::new(),
            next_sequence: 0,
            accepted: Vec::new(),
            notice: None,
            confirm_action: None,
            snapshot_name: String::new(),
            monitor_first: None,
            monitor_second: None,
            item_summary: None,
            icons: Vec::new(),
            pending_icons: None,
            placement: None,
        }
    }

    fn render(&self, context: &mut ViewContext<Self>) -> View {
        let view = self.projected_view();
        let mut header = vec![
            keyed(
                "heading",
                windows_reactor::TextBlock::new()
                    .text(tr(self.page.title()))
                    .font_size(26.0)
                    .automation_heading_level(windows_reactor::AutomationHeadingLevel::Level1),
            ),
            keyed("status", self.status_view(view.as_ref())),
        ];
        if let Some(notice) = &self.notice {
            header.push(keyed("notice", pages::notice(notice.error, &notice.text)));
        }
        let mut body = vec![keyed(
            format!("page-{:?}", self.page),
            pages::page(self, view.as_ref(), context),
        )];
        if let Some(draft) = &self.rule_draft
            && draft.needs_review
        {
            body.push(keyed(
                "rule-review",
                windows_reactor::StackPanel::new().spacing(8.0).children((
                    pages::notice(
                        true,
                        &tr("规则草稿基于较旧的修订。检查草稿后，明确选择重试或放弃。"),
                    ),
                    windows_reactor::StackPanel::new()
                        .orientation(windows_reactor::Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            pages::button(context.message(Message::RetryRule), "检查后重试"),
                            pages::button(context.message(Message::DiscardRule), "放弃规则草稿"),
                        )),
                )),
            ));
        }
        if let Some(confirmation) = &self.confirm_action {
            let token = confirmation.token;
            let action_label = tr(confirmation_label(&confirmation.command))
                .trim_end_matches('…')
                .to_owned();
            let text = match &confirmation.command {
                SettingsCommand::Action { action } => action_confirmation_text(action),
                SettingsCommand::Rule {
                    change: RuleChange::Delete { .. },
                } => tr("删除此规则后无法从设置中恢复。是否继续？"),
                _ => tr("请确认此操作。"),
            };
            // A distinct owner per token prevents a late native completion from
            // invoking the callback of a newer confirmation in the same XAML root.
            body.push(keyed(
                format!("confirmation-{token}"),
                windows_reactor::Border::new().content_dialog(
                    ContentDialog::new()
                        .is_open(true)
                        .title(&action_label)
                        .primary_button_text(&action_label)
                        .close_button_text(tr("取消"))
                        .content(
                            windows_reactor::TextBlock::new()
                                .text(text)
                                .text_wrapping(windows_reactor::TextWrapping::Wrap),
                        )
                        .on_closed(
                            context.callback(move |result| Message::DialogClosed(token, result)),
                        ),
                ),
            ));
        }
        body.push(keyed(
            "close",
            pages::button(context.message(Message::Close), "关闭设置"),
        ));

        let item = |page: Page| {
            keyed(
                page.tag(),
                NavigationViewItem::new()
                    .tag(page.tag())
                    .icon(page.icon())
                    .is_selected(page == self.page)
                    .content(windows_reactor::TextBlock::new().text(tr(page.title()))),
            )
        };
        NavigationView::new()
            .automation_id("SettingsNavView")
            .horizontal_alignment(windows_reactor::HorizontalAlignment::Stretch)
            .vertical_alignment(windows_reactor::VerticalAlignment::Stretch)
            .pane_display_mode(self.pane_display_mode())
            // The only hamburger lives in the native title bar.
            .is_pane_toggle_button_visible(false)
            .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .is_settings_visible(false)
            .is_pane_open(self.pane_open)
            .open_pane_length(240.0)
            // The native TitleBar above already displays "PecoFence 设置"; setting pane_title
            // while both pane toggle and back buttons are hidden causes WinUI 3's
            // PaneTitleTextBlock to overlap the first NavigationViewItem ("常规").
            .pane_title("")
            .on_is_pane_open_changed(context.callback(Message::PaneOpenChanged))
            .on_display_mode_changed(context.callback(Message::NavigationModeChanged))
            .on_selected_tag_changed(context.callback(Message::SelectPage))
            .keyed_menu_items(Page::all().map(item))
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::STAR])
                    .children((
                        windows_reactor::Border::new()
                            .padding(windows_reactor::Thickness {
                                left: 24.0,
                                top: 16.0,
                                right: 24.0,
                                bottom: 12.0,
                            })
                            .content(
                                windows_reactor::StackPanel::new()
                                    .spacing(10.0)
                                    .keyed_children(header),
                            ),
                        windows_reactor::ScrollViewer::new()
                            .automation_id("SettingsContentScrollViewer")
                            .grid_row(1)
                            .horizontal_alignment(windows_reactor::HorizontalAlignment::Stretch)
                            .vertical_alignment(windows_reactor::VerticalAlignment::Stretch)
                            .vertical_scroll_bar_visibility(
                                windows_reactor::ScrollBarVisibility::Auto,
                            )
                            .horizontal_scroll_bar_visibility(
                                windows_reactor::ScrollBarVisibility::Disabled,
                            )
                            .content(
                                windows_reactor::Border::new()
                                    .padding(windows_reactor::Thickness {
                                        left: 24.0,
                                        top: 4.0,
                                        right: 24.0,
                                        bottom: 24.0,
                                    })
                                    .content(
                                        windows_reactor::StackPanel::new()
                                            .spacing(14.0)
                                            .max_width(920.0)
                                            .keyed_children(body),
                                    ),
                            ),
                    )),
            )
            .into()
    }

    pub(crate) fn pane_display_mode(&self) -> NavigationViewPaneDisplayMode {
        if self.pane_override == Some(false) {
            NavigationViewPaneDisplayMode::LeftCompact
        } else if self.pane_open && self.placement.is_none_or(|p| p.width >= 1008) {
            // Explicit Left avoids WinUI 3's Auto-mode initial 0-width Compact->Expanded
            // race that leaves MenuItemsScrollViewer stuck at 48px inside a 240px PaneRoot.
            NavigationViewPaneDisplayMode::Left
        } else {
            NavigationViewPaneDisplayMode::Auto
        }
    }

    pub(crate) fn open_pane_length(&self) -> f64 {
        if self.pane_open { 240.0 } else { 48.0 }
    }

    pub(crate) fn window_size(&self) -> Option<(i32, i32)> {
        self.placement.map(|p| (p.width, p.height))
    }

    pub(crate) fn navigate(&mut self, page: Page) {
        self.page = page;
        self.notice = None;
        if self.navigation_mode != NavigationViewDisplayMode::Expanded {
            self.pane_open = false;
            self.overlay_open = false;
        }
        tracing::info!(
            ?page,
            open = self.pane_open,
            open_pane_length = self.open_pane_length(),
            mode = ?self.navigation_mode,
            window_size = ?self.window_size(),
            "settings: page navigated"
        );
    }

    pub(crate) fn projected_view(&self) -> Option<SettingsView> {
        let mut view = self.view.clone()?;
        for accepted in &self.accepted {
            apply_command(&mut view, &accepted.command);
        }
        for pending in self.inflight.iter().chain(self.pending.iter()) {
            if pending.request.base.workspace == view.stamp.workspace {
                apply_command(&mut view, &pending.request.command);
            }
        }
        for (key, draft) in &self.title_drafts {
            if let Some(content) = view.contents.iter_mut().find(|content| {
                content.content_id == key.content && content.container_id == key.container
            }) {
                content.title.clone_from(&draft.value);
            }
        }
        Some(view)
    }

    fn status_view(&self, view: Option<&SettingsView>) -> View {
        let text = self.status_text(view);
        let issue = view.and_then(|view| view.save_issue.as_ref().or(view.load_issue.as_ref()));
        let busy = issue.is_none()
            && view.is_some_and(|view| {
                view.saving || view.closing || self.inflight.is_some() || !self.pending.is_empty()
            });
        let mut rows = Vec::new();
        if busy {
            rows.push(keyed(
                "progress",
                windows_reactor::ProgressBar::new()
                    .is_indeterminate(true)
                    .height(3.0)
                    .automation_name(&text),
            ));
        }
        if self.page == Page::Layout && view.is_some() {
            // The Layout page's storage card shows the state, the issue and its actions.
        } else if let Some(issue) = issue {
            rows.push(keyed("problem", pages::notice(true, issue)));
        } else {
            rows.push(keyed(
                "summary",
                windows_reactor::TextBlock::new()
                    .text(text)
                    .text_wrapping(windows_reactor::TextWrapping::Wrap),
            ));
        }
        windows_reactor::StackPanel::new()
            .spacing(8.0)
            .keyed_children(rows)
            .into()
    }

    pub(crate) fn status_text(&self, view: Option<&SettingsView>) -> String {
        let Some(view) = view else {
            return tr("正在连接设置工作区…");
        };
        if view.closing {
            return tr("正在等待保存后退出应用；可以取消退出等待。");
        }
        if let Some(issue) = &view.save_issue {
            return format!("{} {}", tr("保存遇到问题："), issue);
        }
        if view.saving {
            return tr("正在保存…");
        }
        if self.inflight.is_some() || !self.pending.is_empty() {
            return tr("正在应用更改…");
        }
        if self.accepted.last().is_some_and(|accepted| {
            accepted.stamp.workspace == view.stamp.workspace
                && view
                    .committed_revision
                    .is_none_or(|revision| revision < accepted.stamp.revision)
        }) {
            return tr("更改已应用，正在等待保存。");
        }
        if self.rule_draft.as_ref().is_some_and(|draft| draft.dirty) {
            return tr("规则草稿尚未提交。");
        }
        if self
            .title_drafts
            .values()
            .chain(self.title_color_drafts.values())
            .any(|draft| draft.submitted.is_none())
        {
            return tr("文本草稿尚未提交。");
        }
        if view.dirty {
            return tr("工作区有尚未保存的修改。");
        }
        if view
            .committed_revision
            .is_some_and(|revision| revision >= view.stamp.revision)
        {
            return tr("所有更改已保存。");
        }
        tr("等待保存状态…")
    }

    pub(crate) fn content(&self, key: ContentKey) -> Option<&ContentOptions> {
        self.view
            .as_ref()?
            .contents
            .iter()
            .find(|content| Self::key(content) == key)
    }

    pub(crate) fn key(content: &ContentOptions) -> ContentKey {
        ContentKey {
            content: content.content_id,
            container: content.container_id,
        }
    }

    pub(crate) fn collection_target(&self, index: usize) -> Option<Target> {
        let content = self
            .view
            .as_ref()?
            .contents
            .iter()
            .filter(|content| content.is_collection)
            .nth(index)?;
        Some(if content.is_inbox {
            Target::Inbox
        } else {
            Target::Collection(content.content_id)
        })
    }

    pub(crate) fn apply_pending_icons(&mut self) {
        let Some(hwnd) = self.shared.hwnd.get() else {
            return;
        };
        let Some((small, big)) = self.pending_icons.take() else {
            return;
        };
        self.icons.clear();
        for (which, (pixels, bgra)) in [(0usize, small), (1usize, big)] {
            if let Ok(icon) = OwnedIcon::from_bgra(pixels, &bgra) {
                window::send_message(hwnd, 0x0080, which, icon.raw());
                self.icons.push(icon);
            }
        }
    }
}

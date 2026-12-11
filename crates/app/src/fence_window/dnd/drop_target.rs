//! OLE `IDropTarget` implementation (`FenceDropHandler`) and drop highlight feedback.

use super::*;
use crate::app::fileops::filter_folder_paths;
use crate::commands::FenceCmd;

pub(in crate::fence_window) struct Feedback {
    pub(in crate::fence_window) effect: DropEffect,
    /// Badge for the drag image; None when the view was unavailable.
    pub(in crate::fence_window) description: Option<(DropImage, &'static str, String)>,
    pub(in crate::fence_window) hwnd: HWND,
}

/// This window's OLE drop target: files from Explorer / other programs and our own fences (the
/// latter via `INTERNAL_DRAG`), plus browser links. Highlights the exact target while hovering
/// — a tab pill, a folder item, the insertion caret of a 手动 fence, or the whole content — and
/// keeps the shell's drag image (with its "移动到 …" badge) informed through
/// `IDropTargetHelper`, as Explorer's folder views do.
pub(in crate::fence_window) struct FenceDropHandler {
    pub(in crate::fence_window) queue: CommandQueue,
    pub(in crate::fence_window) view: Rc<RefCell<Option<FenceViewState>>>,
    pub(in crate::fence_window) kind: DropKind,
    pub(in crate::fence_window) behavior: Rc<Behavior>,
    /// The shell's drag-image helper (None when the shell refused to create it).
    pub(in crate::fence_window) helper: Option<dragdrop::DropTargetHelper>,
    /// The data object of the drag in progress (DragEnter … DragLeave / Drop); the drop
    /// description is written onto it.
    pub(in crate::fence_window) data: Option<IDataObject>,
    /// Last description written, so an unchanged badge costs no `SetData` per DragOver.
    pub(in crate::fence_window) last_description: Option<(DropImage, &'static str, String)>,
    /// The drag is held with the right button (seen in DragEnter / DragOver, where the button
    /// is still down): the drop ends in Explorer's Move / Copy / Shortcut / Cancel menu.
    pub(in crate::fence_window) right_button: bool,
    /// DragOver cadence of the hover in progress (diagnostics, logged at DragLeave / Drop).
    pub(in crate::fence_window) over_stats: OverStats,
}

/// How smoothly the shell's drag image was fed while a drag hovered this window: OLE calls
/// DragOver at mouse-message rate and the image only moves when we answer, so a long gap or
/// a slow handler is what the user sees as the dragged icon stuttering.
#[derive(Default, Clone, Copy)]
pub(in crate::fence_window) struct OverStats {
    pub(in crate::fence_window) calls: u32,
    pub(in crate::fence_window) last: Option<Instant>,
    pub(in crate::fence_window) max_gap: Duration,
    pub(in crate::fence_window) max_handler: Duration,
}

impl OverStats {
    fn begin(&mut self) -> Instant {
        let now = Instant::now();
        if let Some(last) = self.last {
            self.max_gap = self.max_gap.max(now.duration_since(last));
        }
        self.last = Some(now);
        self.calls += 1;
        now
    }

    fn end(&mut self, started: Instant) {
        self.max_handler = self.max_handler.max(started.elapsed());
    }

    /// Logs the hover's cadence (info when it stuttered) and resets.
    fn report(&mut self, what: &str) {
        let ms = |d: Duration| (d.as_secs_f32() * 1000.0 * 10.0).round() / 10.0;
        if self.calls > 0 {
            if self.max_gap > Duration::from_millis(100)
                || self.max_handler > Duration::from_millis(7)
            {
                tracing::info!(
                    what,
                    calls = self.calls,
                    max_gap_ms = ms(self.max_gap),
                    max_handler_ms = ms(self.max_handler),
                    "drag hover stuttered"
                );
            } else {
                tracing::debug!(
                    what,
                    calls = self.calls,
                    max_gap_ms = ms(self.max_gap),
                    max_handler_ms = ms(self.max_handler),
                    "drag hover cadence"
                );
            }
        }
        *self = Self::default();
    }
}

impl FenceDropHandler {
    pub(in crate::fence_window) fn internal() -> Option<InternalDrag> {
        INTERNAL_DRAG.with(|d| d.borrow().clone())
    }

    /// The target a drop at `pt` would hit now, for re-checking it after callbacks that can
    /// pump messages; `None` when the window is hidden, retired or busy.
    fn current_identity(&self, pt: DragPoint, files: bool) -> Option<DropCommitIdentity> {
        let guard = self.view.try_borrow().ok()?;
        let v = guard.as_ref()?;
        (v.panel_host.plugin_panel.is_none() && v.drop_input_available(pt)).then(|| {
            v.drop_commit_identity(v.drop_spot_with(pt.x, pt.y, Self::internal().as_ref(), files))
        })
    }

    /// Resolves the target under `pt`, updates the highlights and returns the effect to report
    /// (plus the badge text for it). `allowed` is the source's effect mask.
    pub(in crate::fence_window) fn feedback(
        &self,
        pt: Option<DragPoint>,
        key_state: u32,
        allowed: u32,
    ) -> Feedback {
        let none = Feedback {
            effect: DropEffect::None,
            description: None,
            hwnd: HWND(std::ptr::null_mut()),
        };
        let Ok(mut guard) = self.view.try_borrow_mut() else {
            return none;
        };
        let Some(v) = guard.as_mut() else {
            return none;
        };
        if v.panel_host.plugin_panel.is_some() || pt.is_some_and(|pt| !v.drop_input_available(pt)) {
            v.file_view.drag_scroll = None;
            v.apply_drop_feedback(None);
            return none;
        }
        let Some(pt) = pt else {
            v.file_view.drag_scroll = None;
            if v.snap_scroll() {
                let _ = v.redraw_content();
            }
            v.apply_drop_feedback(None);
            if v.animation.peeking {
                // Unrolled by the drag dwell: roll back once the drag has ended outside (the
                // close timer re-arms itself while the button is still down).
                window::set_timer(v.hwnd, TIMER_PEEK_CLOSE, PEEK_CLOSE_MS);
            }
            return Feedback {
                hwnd: v.hwnd,
                ..none
            };
        };
        let internal = Self::internal();
        v.file_view.drop_launch = self.kind == DropKind::Files;
        let spot = v.drop_spot_at(pt.x, pt.y, internal.as_ref());
        v.apply_drop_feedback(Some(spot));
        v.update_drag_dwell(self.behavior.hover_peek.get());
        v.update_drag_scroll(pt);
        if let Some(it) = spot.launch.and_then(|i| v.file_view.items.get(i)) {
            let effect = launch_effect(allowed);
            return Feedback {
                effect,
                description: Some(launch_description(effect, it.name.clone())),
                hwnd: v.hwnd,
            };
        }
        let effect = match self.kind {
            DropKind::None => DropEffect::None,
            // A browser usually offers COPY|LINK: Link when it may, else the best it allows.
            DropKind::Url => dragdrop::resolve(DropEffect::Link, allowed),
            DropKind::Files => {
                if spot.self_drop {
                    // Same-folder drag: Explorer shows "not allowed" too.
                    DropEffect::None
                } else if internal.is_some() && spot.folder.is_none() {
                    // Fence membership has no copy / link; only a folder target honours the
                    // modifiers (our own source offers every effect, so no clipping needed).
                    DropEffect::Move
                } else {
                    let folder = spot
                        .folder
                        .and_then(|i| v.file_view.items.get(i))
                        .map(|it| it.path.as_path());
                    folder_effect(folder, key_state, allowed)
                }
            }
        };
        // What the badge names: the tab pill, the folder, or the fence being shown.
        let insert = if let Some(t) = spot.tab.and_then(|i| v.title_bar.tabs.get(i)) {
            t.title.clone()
        } else if let Some(it) = spot.folder.and_then(|i| v.file_view.items.get(i)) {
            it.name.clone()
        } else {
            v.title_bar
                .tabs
                .iter()
                .find(|t| t.id == v.active)
                .map(|t| t.title.clone())
                .unwrap_or_else(|| v.title_bar.title.clone())
        };
        Feedback {
            effect,
            description: Some(drop_description(effect, insert)),
            hwnd: v.hwnd,
        }
    }

    /// Writes the badge onto the data object when it changed (no borrow held: the source may
    /// live on this thread).
    pub(in crate::fence_window) fn describe(
        &mut self,
        description: Option<(DropImage, &'static str, String)>,
    ) {
        let (Some(desc), Some(data)) = (description, self.data.as_ref()) else {
            return;
        };
        if self.last_description.as_ref() == Some(&desc) {
            return;
        }
        dragdrop::set_drop_description(data, desc.0, desc.1, &desc.2);
        self.last_description = Some(desc);
    }

    /// The drag is over (left or dropped): the badge is cleared so the source's next target
    /// starts from the default image, and the data object is released.
    pub(in crate::fence_window) fn forget_data(&mut self, clear_description: bool) {
        if let Some(data) = self.data.take()
            && clear_description
            && self.last_description.is_some()
        {
            dragdrop::set_drop_description(&data, DropImage::Invalid, "", "");
        }
        self.last_description = None;
    }
}

impl DropHandler for FenceDropHandler {
    fn drag_enter(
        &mut self,
        data: &IDataObject,
        key_state: u32,
        pt: DragPoint,
        allowed: u32,
    ) -> DropEffect {
        self.kind = if self
            .view
            .borrow()
            .as_ref()
            .is_some_and(|v| v.panel_host.plugin_panel.is_some())
        {
            DropKind::None
        } else if dragdrop::has_hdrop(data) {
            DropKind::Files
        } else if dragdrop::has_inet_url(data) {
            DropKind::Url
        } else {
            DropKind::None
        };
        self.data = Some(data.clone());
        self.last_description = None;
        self.right_button = key_state & dragdrop::MK_RBUTTON != 0;
        let fb = if self.kind == DropKind::None {
            // Nothing we take: no highlight, but the helper still tracks the image over us.
            let hwnd = self
                .view
                .try_borrow()
                .ok()
                .and_then(|g| g.as_ref().map(|v| v.hwnd))
                .unwrap_or(HWND(std::ptr::null_mut()));
            Feedback {
                effect: DropEffect::None,
                description: None,
                hwnd,
            }
        } else {
            self.feedback(Some(pt), key_state, allowed)
        };
        self.describe(fb.description);
        if let Some(h) = &self.helper
            && !fb.hwnd.0.is_null()
        {
            h.drag_enter(fb.hwnd, data, pt, fb.effect);
        }
        fb.effect
    }

    fn drag_over(&mut self, key_state: u32, pt: DragPoint, allowed: u32) -> DropEffect {
        let started = self.over_stats.begin();
        if self.kind == DropKind::None {
            if let Some(h) = &self.helper {
                h.drag_over(pt, DropEffect::None);
            }
            self.over_stats.end(started);
            return DropEffect::None;
        }
        self.right_button = key_state & dragdrop::MK_RBUTTON != 0;
        let fb = self.feedback(Some(pt), key_state, allowed);
        self.describe(fb.description);
        if let Some(h) = &self.helper {
            h.drag_over(pt, fb.effect);
        }
        self.over_stats.end(started);
        fb.effect
    }

    fn drag_leave(&mut self) {
        self.over_stats.report("leave");
        self.feedback(None, 0, 0);
        self.forget_data(true);
        if let Some(h) = &self.helper {
            h.drag_leave();
        }
    }

    fn drop(
        &mut self,
        data: &IDataObject,
        key_state: u32,
        pt: DragPoint,
        allowed: u32,
    ) -> DropEffect {
        self.over_stats.report("drop");
        let drop_started = Instant::now();
        let kind = std::mem::replace(&mut self.kind, DropKind::None);
        let files = kind == DropKind::Files;
        let internal = Self::internal();
        // Resolve the target and clear the highlights under one borrow.
        let resolved = self.view.try_borrow_mut().ok().and_then(|mut g| {
            g.as_mut()
                .filter(|v| v.drop_input_available(pt) && v.panel_host.plugin_panel.is_none())
                .map(|v| {
                    let spot = v.drop_spot_with(pt.x, pt.y, internal.as_ref(), files);
                    let tab_fence = spot.tab.and_then(|i| v.title_bar.tabs.get(i)).map(|t| t.id);
                    let folder = spot
                        .folder
                        .and_then(|i| v.file_view.items.get(i))
                        .map(|it| it.path.clone());
                    let launch = spot
                        .launch
                        .and_then(|i| v.file_view.items.get(i))
                        .map(|it| (it.id, it.path.clone(), it.name.clone()));
                    v.file_view.drag_scroll = None;
                    if v.snap_scroll() {
                        let _ = v.redraw_content();
                    }
                    v.apply_drop_feedback(None);
                    (
                        spot,
                        v.active,
                        tab_fence,
                        folder,
                        v.hwnd,
                        v.drop_commit_identity(spot),
                        launch,
                    )
                })
        });
        self.forget_data(false);
        // A right-button drag ends in Explorer's Move / Copy / Shortcut / Cancel menu instead
        // of the silent default. The menu loop runs with no borrow held, after the helper has
        // taken the drag image down (`image_dropped`).
        let right = std::mem::take(&mut self.right_button) || key_state & dragdrop::MK_RBUTTON != 0;
        let mut image_dropped = false;
        let mut drop_image = |effect: DropEffect| {
            if let Some(h) = &self.helper
                && !image_dropped
            {
                image_dropped = true;
                h.drop(data, pt, effect);
            }
        };
        let expected = resolved.as_ref().map(|value| value.5.clone());
        if let Some((_, _, _, _, hwnd, _, Some((item, target, name)))) = resolved.clone() {
            // Files dropped on a program open with it; they are never imported instead (the
            // gesture asked for "open", not for a move into this fence).
            let mut effect = launch_effect(allowed);
            // Starting the program can take a moment: the drag image goes down first.
            drop_image(effect);
            if effect != DropEffect::None && right && !open_with_menu(hwnd, pt, &name) {
                effect = DropEffect::None;
            }
            // The menu and the data object can pump messages: open only for the same target.
            if effect != DropEffect::None && self.current_identity(pt, files) != expected {
                effect = DropEffect::None;
            }
            if effect != DropEffect::None {
                effect = dragdrop::delegate_drop(&target, data, key_state, pt, allowed)
                    .unwrap_or_else(|e| {
                        tracing::warn!(program = %target.display(), error = %e, "drop on program failed");
                        DropEffect::None
                    });
                self.queue.push(Command::Fence(FenceCmd::LaunchDrop {
                    item,
                    name,
                    opened: effect != DropEffect::None,
                }));
            }
            tracing::info!(
                ?effect,
                ms = drop_started.elapsed().as_secs_f32() * 1000.0,
                "drop on program"
            );
            return effect;
        }
        let mut pending = None;
        let effect = 'resolve: {
            let Some((spot, active, tab_fence, folder, hwnd, _, _)) = resolved else {
                break 'resolve DropEffect::None;
            };
            let to = tab_fence.unwrap_or(active);
            match kind {
                DropKind::None => DropEffect::None,
                DropKind::Url => {
                    let Some(url) = dragdrop::inet_url(data) else {
                        break 'resolve DropEffect::None;
                    };
                    let mut effect = dragdrop::resolve(DropEffect::Link, allowed);
                    if effect == DropEffect::None {
                        break 'resolve DropEffect::None;
                    }
                    if right {
                        drop_image(effect);
                        effect = right_drag_menu(hwnd, pt, effect, &[effect]);
                        if effect == DropEffect::None {
                            break 'resolve DropEffect::None;
                        }
                    }
                    let name = dragdrop::file_group_descriptor_name(data);
                    pending = Some(Command::Fence(FenceCmd::ExternalUrlDrop { url, name, to }));
                    effect
                }
                DropKind::Files if internal.is_some() => {
                    let Some(d) = internal else {
                        break 'resolve DropEffect::None;
                    };
                    if spot.self_drop {
                        break 'resolve DropEffect::None;
                    }
                    if let Some(folder) = folder {
                        // Only a folder target honours the modifiers (our own source offers
                        // every effect, so `allowed` never clips them).
                        let paths = filter_folder_paths(d.paths, &folder);
                        let effect = folder_effect(Some(&folder), key_state, allowed);
                        let (Some(mode), false) = (transfer_mode(effect), paths.is_empty()) else {
                            break 'resolve DropEffect::None;
                        };
                        pending = Some(Command::Fence(FenceCmd::DropIntoFolder {
                            paths,
                            folder,
                            fence: active,
                            mode,
                        }));
                        break 'resolve effect;
                    }
                    if let Some(index) = spot.insert {
                        pending = Some(Command::Fence(FenceCmd::ReorderItems {
                            fence: active,
                            items: d.items,
                            index,
                        }));
                        break 'resolve DropEffect::Move;
                    }
                    if to == d.from {
                        break 'resolve DropEffect::None;
                    }
                    pending = Some(Command::Fence(FenceCmd::MoveItems { items: d.items, to }));
                    DropEffect::Move
                }
                DropKind::Files => {
                    let paths = dragdrop::hdrop_paths(data);
                    if paths.is_empty() {
                        break 'resolve DropEffect::None;
                    }
                    let mut effect = folder_effect(folder.as_deref(), key_state, allowed);
                    if effect == DropEffect::None {
                        // The source offers nothing we can do with files (LINK-only, say).
                        break 'resolve DropEffect::None;
                    }
                    let folder_paths = folder
                        .as_ref()
                        .map(|f| filter_folder_paths(paths.clone(), f));
                    if folder_paths.as_ref().is_some_and(|p| p.is_empty()) {
                        // Already in that folder / the folder itself: Explorer does nothing.
                        break 'resolve DropEffect::None;
                    }
                    if right {
                        drop_image(effect);
                        let candidates: &[DropEffect] = if folder
                            .as_deref()
                            .is_some_and(pecofence_platform::shell::is_recycle_bin_path)
                        {
                            &[DropEffect::Move]
                        } else {
                            &[DropEffect::Move, DropEffect::Copy, DropEffect::Link]
                        };
                        let choices = right_drag_choices(candidates, allowed);
                        effect = right_drag_menu(hwnd, pt, effect, &choices);
                    }
                    let Some(mode) = transfer_mode(effect) else {
                        break 'resolve DropEffect::None;
                    };
                    match (folder, folder_paths) {
                        (Some(folder), Some(paths)) => {
                            pending = Some(Command::Fence(FenceCmd::DropIntoFolder {
                                paths,
                                folder,
                                fence: active,
                                mode,
                            }))
                        }
                        _ => {
                            pending =
                                Some(Command::Fence(FenceCmd::ExternalDrop { paths, to, mode }))
                        }
                    }
                    effect
                }
            }
        };
        // IDataObject access and right-drag menus can pump native messages. Do
        // not send an action to a hidden/replaced target or report Move to the
        // source unless the action was actually accepted for that same target.
        let effect = commit_drop(
            pending,
            effect,
            expected.as_ref(),
            || self.current_identity(pt, files),
            &self.queue,
        );
        drop_image(effect);
        let spent = drop_started.elapsed();
        if spent > Duration::from_millis(8) {
            tracing::info!(
                ms = spent.as_secs_f32() * 1000.0,
                ?effect,
                "slow Drop handler"
            );
        }
        effect
    }
}

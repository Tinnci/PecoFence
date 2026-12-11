//! Typed views (`FileWindow`, `PanelWindow`) over `FenceWindow`.

use super::super::*;
use super::FenceWindow;

pub struct FileWindow<'a>(&'a FenceWindow);
/// Panel operations are available only while plugin content is mounted.
pub struct PanelWindow<'a>(&'a FenceWindow);

impl FenceWindow {
    pub fn files(&self) -> Option<FileWindow<'_>> {
        self.view
            .borrow()
            .as_ref()
            .filter(|v| !v.panel_host.is_panel)
            .map(|_| FileWindow(self))
    }
    pub fn panel(&self) -> Option<PanelWindow<'_>> {
        self.try_panel().ok().flatten()
    }

    /// A modal view borrow requires retrying rather than dropping an update.
    pub(crate) fn try_panel(
        &self,
    ) -> std::result::Result<Option<PanelWindow<'_>>, std::cell::BorrowError> {
        Ok(self
            .view
            .try_borrow()?
            .as_ref()
            .filter(|v| v.panel_host.is_panel)
            .map(|_| PanelWindow(self)))
    }
}

impl FileWindow<'_> {
    /// Replaces the item list with layout motion (see `FenceViewState::replace_items`).
    pub fn set_items(&self, items: Vec<ItemView>) {
        self.0.with_view(|v| {
            // Selection / focus / hover ride along by item id (`remap_item_state`), so a sort,
            // a reorder drop, a rename or a watcher refresh keeps them on the same items while
            // the layout glide moves those items to their new cells.
            v.replace_items(if v.panel_host.plugin_panel.is_some() {
                Vec::new()
            } else {
                items
            });
            v.file_view.drop_insert = None;
            // The caret's slot index means nothing in the new list.
            v.file_view.caret_shown = None;
            v.file_view.caret_alpha = Tween::at(0.0, Instant::now());
            if let Some(PressTarget::Item(_)) = v.title_bar.pressed {
                v.title_bar.pressed = None;
                v.title_bar.press_inside = false;
            }
            v.file_view.type_ahead.clear();
            v.cancel_pending_rename();
            v.hide_tip();
            if let Some(s) = v.file_view.scroll_restore {
                // Tab switch: the new tab's items are here, back to where that tab was
                // (the redraw clamps to its content; `set_layout` consumes the value).
                v.file_view.scroll_y = s;
            }
            let _ = v.redraw();
            // The item under a stationary pointer may have changed: re-hit-test from the loop.
            v.request_hover_refresh();
        });
    }
    /// A portal rename changes its path-derived id. Re-key the old view before replacing
    /// its items so selection, keyboard focus and layout motion follow the renamed file.
    pub fn rekey_item(&self, old: ItemId, new: ItemId) {
        if old == new {
            return;
        }
        self.0.with_view(|v| {
            if let Some(item) = v.file_view.items.iter_mut().find(|it| it.id == old) {
                item.id = new;
                if let Some(motion) = v.file_view.item_motion.remove(&old) {
                    v.file_view.item_motion.insert(new, motion);
                }
                let now = Instant::now();
                v.file_view.item_hover.prune(now, |id| *id != old);
                v.file_view.item_sel.prune(now, |id| *id != old);
                v.file_view.drop_fades.prune(now, |id| *id != old);
                if v.file_view.renaming == Some(old) {
                    v.file_view.renaming = Some(new);
                }
            }
        });
    }
    /// Scrolls item `item` fully into view at once (no glide) and redraws, so the caller can
    /// place a popup on its final label rect (LVM_EDITLABEL ensures visibility before the
    /// edit opens).
    pub fn ensure_item_visible_now(&self, item: ItemId) {
        self.0.with_view(|v| {
            let Some(i) = v.file_view.items.iter().position(|it| it.id == item) else {
                return;
            };
            if let Some(t) = v.file_view.scroll_anim.take() {
                v.file_view.scroll_y = t.target().clamp(0.0, v.scroll_max());
            }
            let before = v.file_view.scroll_y;
            v.scroll_into_view(i, false);
            if v.file_view.scroll_y != before && !v.animation.rolled_up {
                let _ = v.redraw_content();
            }
        });
    }
    /// Items on the clipboard via 剪切: drawn at half alpha until the clipboard changes.
    pub fn set_cut_items(&self, cut: &HashSet<ItemId>) {
        self.0.with_view(|v| {
            if &v.file_view.cut != cut {
                v.file_view.cut = cut.clone();
                let _ = v.redraw_content();
            }
        });
    }
    /// Details columns shown (修改日期, 类型, 大小) for the fence being shown.
    pub fn set_columns_visible(&self, visible: [bool; 3]) {
        self.0.with_view(|v| {
            if v.file_view.columns_visible != visible {
                v.file_view.columns_visible = visible;
                if v.file_view.layout == ViewLayout::Details {
                    let _ = v.redraw();
                }
            }
        });
    }
    /// Item whose inline rename edit is open (None = closed): its label stays folded under
    /// the edit box instead of unfolding to the full name.
    pub fn set_renaming(&self, item: Option<ItemId>) {
        self.0.with_view(|v| {
            if v.file_view.renaming != item {
                v.file_view.renaming = item;
                if let Some(item) = item
                    && let Some(index) = v.file_view.items.iter().position(|it| it.id == item)
                {
                    // New items enter rename without a preceding click. Keep keyboard
                    // actions on the edited item after the popup closes.
                    v.select_only(index);
                }
                if !v.animation.rolled_up {
                    let _ = v.redraw_content();
                }
                if item.is_none() {
                    v.resume_peek_close();
                }
            }
        });
    }
    pub fn set_icon_size(&self, size: u32) {
        self.0.with_view(|v| {
            v.file_view.icon_size = size;
            v.drop_icons_for_reload();
            v.snap_item_motion();
            let _ = v.redraw();
        });
    }
    /// Details column widths (修改日期, 类型, 大小) for the fence being shown.
    pub fn set_column_widths(&self, widths: [f32; 3]) {
        self.0.with_view(|v| {
            if v.file_view.column_widths != widths && v.file_view.col_drag.is_none() {
                v.file_view.column_widths = widths;
                if v.file_view.layout == ViewLayout::Details {
                    let _ = v.redraw_content();
                }
            }
        });
    }
    pub fn set_portal_deco(
        &self,
        health: Option<pecofence_core::portal::PortalHealth>,
        folder_icon: bool,
        up_button: bool,
        navigate_folders: bool,
    ) {
        self.0.with_view(|v| {
            let deco = TitleDeco {
                folder_icon,
                up_button,
                captions: false,
            };
            let changed =
                v.title_bar.deco != deco || v.file_view.navigate_folders != navigate_folders;
            let portal_changed = v.file_view.portal_health != health;
            v.title_bar.deco = deco;
            v.file_view.navigate_folders = navigate_folders;
            v.file_view.is_portal = health.is_some();
            v.file_view.portal_health = health;
            if !up_button {
                v.title_bar.up_hovered = false;
                if v.title_bar.pressed == Some(PressTarget::Up) {
                    v.title_bar.pressed = None;
                    v.title_bar.press_inside = false;
                }
            }
            if changed {
                let _ = v.redraw_chrome_only();
            }
            if portal_changed && v.file_view.items.is_empty() && !v.animation.rolled_up {
                // Empty, loading and unavailable are different facts even with zero items.
                let _ = v.redraw_content();
            }
        });
    }
    /// Whether the fence being shown is the desktop Inbox (chooses the empty-state text).
    pub fn set_is_inbox(&self, on: bool) {
        self.0.with_view(|v| {
            if v.file_view.is_inbox != on {
                v.file_view.is_inbox = on;
                if v.file_view.items.is_empty() {
                    let _ = v.redraw();
                }
            }
        });
    }
    /// Switches between the icon grid and the List / Details rows.
    pub fn set_layout(&self, layout: ViewLayout) {
        self.0.with_view(|v| {
            // Consumes the tab switch's pending offset either way (see `set_tabs`).
            let restore = v.file_view.scroll_restore.take();
            if v.file_view.layout == layout {
                return;
            }
            v.file_view.layout = layout;
            v.file_view.scroll_anim = None;
            // A genuine layout change starts at the top; a tab switch between tabs of
            // different layouts keeps the restored offset (the redraw clamps it).
            v.file_view.scroll_y = restore.unwrap_or(0.0);
            v.file_view.header_hover = None;
            v.file_view.header_fades.clear();
            v.reset_item_fades();
            v.drop_icons_for_reload();
            v.snap_item_motion();
            let _ = v.redraw();
        });
    }
    /// Current sort, shown by the details header (chevron on the active column).
    pub fn set_sort_indicator(&self, sort: SortMode, reverse: bool) {
        self.0.with_view(|v| {
            if v.file_view.sort != sort || v.file_view.sort_reverse != reverse {
                v.file_view.sort = sort;
                v.file_view.sort_reverse = reverse;
                if v.file_view.layout == ViewLayout::Details {
                    let _ = v.redraw_content();
                }
            }
        });
    }
    /// "按时间分组": the items sit under 今天 / 昨天 / 本周 / 本月 / 更早 section headers, in
    /// every layout. Push it before `set_items` so the layout glide targets the new sections.
    pub fn set_group_by_date(&self, on: bool) {
        self.0.with_view(|v| {
            if v.file_view.group_by_date == on {
                return;
            }
            v.file_view.group_by_date = on;
            // The cells a running glide was computed for no longer exist.
            v.snap_item_motion();
            let _ = v.redraw_content();
        });
    }
    pub fn set_spacing(&self, spacing: Spacing) {
        self.0.with_view(|v| {
            if v.file_view.spacing != spacing {
                v.file_view.spacing = spacing;
                for item in &mut v.file_view.items {
                    item.label = None;
                }
                v.snap_item_motion();
                let _ = v.redraw();
            }
        });
    }
}

impl PanelWindow<'_> {
    /// One-row widgets show their capsule layout; taller ones the full layout.
    pub fn set_presentation(&self, presentation: pecofence_plugin_api::Presentation) {
        self.0.with_view(|v| {
            let Some(panel) = v.panel_host.plugin_panel.as_mut() else {
                return;
            };
            if panel.presentation() == presentation {
                return;
            }
            panel.set_presentation(presentation);
            panel
                .invalidation
                .request(pecofence_plugin_api::design::FrameInvalidation::Layout);
            let _ = v.redraw_content();
        });
    }

    /// `None` means a modal handler currently holds the view; the caller must retry.
    pub(crate) fn try_apply_panel_update(
        &self,
        key: pecofence_plugin_api::InstanceKey,
        update: &pecofence_plugin_api::PanelUpdate,
    ) -> Option<bool> {
        let _capture_boundary = super::interaction::CaptureReleaseBoundary {
            view: &self.0.view,
            hwnd: self.0.hwnd(),
        };
        let Ok(mut guard) = self.0.view.try_borrow_mut() else {
            return None;
        };
        let Some(view) = guard.as_mut() else {
            return Some(false);
        };
        if view
            .panel_host
            .plugin_panel
            .as_ref()
            .map(|panel| panel.key())
            != Some(key)
        {
            return Some(false);
        }
        if let Err(error) = view.apply_plugin_update(update.clone()) {
            tracing::warn!(%error, "panel update failed");
        }
        Some(true)
    }
}

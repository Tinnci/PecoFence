//! OLE drag-and-drop: internal-drag thread-local, drop policy, drop target, and drag source.

use super::*;

mod drag_source;
mod drop_target;
mod policy;
#[cfg(test)]
mod tests;

pub(in crate::fence_window) use drop_target::FenceDropHandler;
#[cfg(test)]
pub(in crate::fence_window) use policy::effect_for;
pub use policy::filter_folder_paths;
pub(in crate::fence_window) use policy::{
    drop_description, folder_effect, launch_description, launch_effect, open_with_menu,
    right_drag_choices, right_drag_menu, transfer_mode,
};

pub(in crate::fence_window) fn drag_image_fits(w_dip: f32, h_dip: f32) -> bool {
    w_dip <= DRAG_IMAGE_MAX_DIP && h_dip <= DRAG_IMAGE_MAX_DIP
}

/// The items an OLE drag started from one of our fences carries (same-thread modal loop, so a
/// thread-local beside the shell data object is enough — no private clipboard format).
#[derive(Clone, Debug)]
pub(in crate::fence_window) struct InternalDrag {
    pub(in crate::fence_window) from: ContentId,
    pub(in crate::fence_window) items: Vec<ItemId>,
    pub(in crate::fence_window) paths: Vec<PathBuf>,
}

thread_local! {
    pub(in crate::fence_window) static INTERNAL_DRAG: RefCell<Option<InternalDrag>> = const { RefCell::new(None) };
}

/// What a drag would hit at a screen point inside this window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::fence_window) struct DropSpot {
    /// A tab header (targets that tab).
    pub(in crate::fence_window) tab: Option<usize>,
    /// A folder item (files go into the folder).
    pub(in crate::fence_window) folder: Option<usize>,
    /// A program, or a shortcut to one: dropped files open with it (Explorer's semantics).
    pub(in crate::fence_window) launch: Option<usize>,
    /// Insertion index for reordering an internal drag inside its own 手动 fence.
    pub(in crate::fence_window) insert: Option<usize>,
    /// An internal drag over its own fence — its own tab pill, or a content area that cannot
    /// reorder (sorted / portal): no-op, "not allowed" cursor, no highlight.
    pub(in crate::fence_window) self_drop: bool,
}

/// Identity of a resolved drop across data-object callbacks and modal menus.
/// An insertion slot also depends on the entire stable order, not just its index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::fence_window) struct DropCommitIdentity {
    active: ContentId,
    tab: Option<ContentId>,
    folder: Option<(ItemId, PathBuf)>,
    launch: Option<(ItemId, PathBuf)>,
    insertion: Option<(usize, Vec<ItemId>)>,
    self_drop: bool,
}

/// Report an accepted effect only together with its queued action, after any
/// modal/native callback has finished and the original target is still current.
pub(in crate::fence_window) fn commit_drop(
    pending: Option<Command>,
    effect: DropEffect,
    expected: Option<&DropCommitIdentity>,
    current: impl FnOnce() -> Option<DropCommitIdentity>,
    queue: &CommandQueue,
) -> DropEffect {
    let Some(command) = pending else {
        return DropEffect::None;
    };
    if effect == DropEffect::None || expected.is_none() || current().as_ref() != expected {
        return DropEffect::None;
    }
    queue.push(command);
    effect
}

/// What the data object being dragged over us carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::fence_window) enum DropKind {
    None,
    /// `CF_HDROP`: files from Explorer, another program, or one of our own fences.
    Files,
    /// A browser link (`UniformResourceLocatorW`): becomes an Internet Shortcut.
    Url,
}

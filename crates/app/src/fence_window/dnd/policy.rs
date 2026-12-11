//! Drop effect mapping, launch semantics, right-drag context menu, and folder path filtering.

use super::*;

/// The effect to report for a file drag: Explorer's modifier table (Ctrl copy, Shift move, Alt
/// or Ctrl+Shift link) clipped to what the source allows, so a COPY|LINK-only source (a zip
/// folder, a browser's download shelf) gets Copy for a plain drag instead of a Move it never
/// offered.
pub(in crate::fence_window) fn effect_for(key_state: u32, allowed: u32) -> DropEffect {
    dragdrop::resolve(dragdrop::modifier_effect(key_state), allowed)
}

/// The effect for a drop into `folder`: the modifiers decide, except over the Recycle Bin
/// item, which only ever moves (recycles), as Explorer's own bin does.
pub(in crate::fence_window) fn folder_effect(
    folder: Option<&Path>,
    key_state: u32,
    allowed: u32,
) -> DropEffect {
    if folder.is_some_and(pecofence_platform::shell::is_recycle_bin_path) {
        dragdrop::resolve(DropEffect::Move, allowed)
    } else {
        effect_for(key_state, allowed)
    }
}

/// Extensions the shell's executable drop handler starts with the dropped files as arguments.
const LAUNCH_EXTENSIONS: [&str; 4] = ["exe", "com", "bat", "cmd"];

/// A file-system path (not a shell namespace or URL target) to a program.
fn is_program_path(path: &str) -> bool {
    if path.starts_with("::") || path.contains("://") {
        return false;
    }
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| LAUNCH_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether files dropped on an item open with it, as on the Windows desktop: a program, or a
/// `.lnk` whose stored target is one. A shortcut to a folder never qualifies (Explorer would
/// move the files into its target) and neither does an Internet Shortcut. The target is not
/// checked for existence: the shell's link tracking may still resolve it, and if not the shell
/// declines the drop. `shortcut_target` reads the raw stored target (environment variables
/// unexpanded, which leaves the extension intact).
pub(in crate::fence_window) fn opens_dropped_files(
    path: &Path,
    is_folder: bool,
    shortcut_target: impl FnOnce() -> Option<String>,
) -> bool {
    if is_folder || pecofence_platform::shell::is_namespace_path(path) {
        return false;
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        return shortcut_target().is_some_and(|t| is_program_path(&t));
    }
    is_program_path(&path.to_string_lossy())
}

thread_local! {
    /// `opens_dropped_files` by (path, mtime): DragOver runs at mouse rate and a `.lnk` has to
    /// be loaded to know its target. A rewritten shortcut gets a new mtime.
    static LAUNCH_TARGETS: RefCell<HashMap<(PathBuf, i64), bool>> = RefCell::new(HashMap::new());
}

pub(super) fn cached_opens_dropped_files(it: &ItemView) -> bool {
    const LIMIT: usize = 512;
    let key = (it.path.clone(), it.mtime);
    if let Some(hit) = LAUNCH_TARGETS.with(|c| c.borrow().get(&key).copied()) {
        return hit;
    }
    let value = opens_dropped_files(&it.path, it.is_folder, || {
        pecofence_platform::shell::shortcut_target(&it.path)
    });
    LAUNCH_TARGETS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= LIMIT {
            c.clear();
        }
        c.insert(key, value);
    });
    value
}

/// The effect to report over a program target: it opens the files and never takes them, so
/// Copy (or Link, when that is all the source offers) — never a Move the source would follow
/// by deleting its originals.
pub(in crate::fence_window) fn launch_effect(allowed: u32) -> DropEffect {
    dragdrop::resolve(DropEffect::Copy, allowed & !DropEffect::Move.to_raw())
}

/// The drag-image badge over a program target: "用 <程序> 打开" (Explorer's "Open with").
pub(in crate::fence_window) fn launch_description(
    effect: DropEffect,
    name: String,
) -> (DropImage, &'static str, String) {
    match effect {
        DropEffect::None => (DropImage::Invalid, "", String::new()),
        DropEffect::Link => (
            DropImage::Link,
            pecofence_core::i18n::text("用 %1 打开"),
            name,
        ),
        _ => (
            DropImage::Copy,
            pecofence_core::i18n::text("用 %1 打开"),
            name,
        ),
    }
}

pub(in crate::fence_window) fn transfer_mode(effect: DropEffect) -> Option<TransferMode> {
    match effect {
        DropEffect::None => None,
        DropEffect::Copy => Some(TransferMode::Copy),
        DropEffect::Move => Some(TransferMode::Move),
        DropEffect::Link => Some(TransferMode::Link),
    }
}

/// The effects a right-button drag can pick from, in Explorer's menu order, limited to what
/// the source allows and this target performs (`candidates`).
pub(in crate::fence_window) fn right_drag_choices(
    candidates: &[DropEffect],
    allowed: u32,
) -> Vec<DropEffect> {
    [DropEffect::Move, DropEffect::Copy, DropEffect::Link]
        .into_iter()
        .filter(|e| candidates.contains(e) && e.to_raw() & allowed != 0)
        .collect()
}

pub(in crate::fence_window) const CMD_RDRAG_MOVE: u32 = 1;
pub(in crate::fence_window) const CMD_RDRAG_COPY: u32 = 2;
pub(in crate::fence_window) const CMD_RDRAG_LINK: u32 = 3;
pub(in crate::fence_window) const CMD_RDRAG_CANCEL: u32 = 4;

/// Explorer's right-button-drag menu at the drop point (移动到当前位置 / 复制到当前位置 /
/// 在当前位置创建快捷方式 / 取消; the effect the modifiers would have produced is the bold
/// default). Runs a menu loop **with no borrow held**; returns the chosen effect, `None` for
/// 取消 / Esc / a click elsewhere.
pub(in crate::fence_window) fn right_drag_menu(
    owner: HWND,
    pt: DragPoint,
    default: DropEffect,
    choices: &[DropEffect],
) -> DropEffect {
    if choices.is_empty() {
        return DropEffect::None;
    }
    let menu = PopupMenu::new();
    for e in choices {
        match e {
            DropEffect::Move => menu.item(
                CMD_RDRAG_MOVE,
                pecofence_core::i18n::text("移动到当前位置(&M)"),
                false,
                false,
            ),
            DropEffect::Copy => menu.item(
                CMD_RDRAG_COPY,
                pecofence_core::i18n::text("复制到当前位置(&C)"),
                false,
                false,
            ),
            DropEffect::Link => menu.item(
                CMD_RDRAG_LINK,
                pecofence_core::i18n::text("在当前位置创建快捷方式(&S)"),
                false,
                false,
            ),
            DropEffect::None => &menu,
        };
    }
    menu.separator();
    menu.item(
        CMD_RDRAG_CANCEL,
        pecofence_core::i18n::text("取消"),
        false,
        false,
    );
    let default = if choices.contains(&default) {
        default
    } else {
        choices[0]
    };
    match default {
        DropEffect::Move => menu.default_item(CMD_RDRAG_MOVE),
        DropEffect::Copy => menu.default_item(CMD_RDRAG_COPY),
        DropEffect::Link => menu.default_item(CMD_RDRAG_LINK),
        DropEffect::None => &menu,
    };
    match menu.show_classic_context(owner, pt.x, pt.y) {
        CMD_RDRAG_MOVE => DropEffect::Move,
        CMD_RDRAG_COPY => DropEffect::Copy,
        CMD_RDRAG_LINK => DropEffect::Link,
        _ => DropEffect::None,
    }
}

pub(in crate::fence_window) const CMD_RDRAG_OPEN: u32 = 5;

/// The right-button-drag menu over a program: 用 <程序> 打开 (bold default) / 取消. Runs a menu
/// loop **with no borrow held**; true when the user chose to open.
pub(in crate::fence_window) fn open_with_menu(owner: HWND, pt: DragPoint, name: &str) -> bool {
    let menu = PopupMenu::new();
    menu.item(
        CMD_RDRAG_OPEN,
        &pecofence_core::i18n::format("用 {0} 打开(&O)", &[name.to_string()]),
        false,
        false,
    );
    menu.separator();
    menu.item(
        CMD_RDRAG_CANCEL,
        pecofence_core::i18n::text("取消"),
        false,
        false,
    );
    menu.default_item(CMD_RDRAG_OPEN);
    menu.show_classic_context(owner, pt.x, pt.y) == CMD_RDRAG_OPEN
}

/// Drops paths that already live in `folder`, are `folder` itself or contain it (a folder can
/// neither be moved into itself nor into one of its own subfolders). Namespace items (the
/// Recycle Bin, ...) are not files and are dropped as well.
pub fn filter_folder_paths(paths: Vec<PathBuf>, folder: &Path) -> Vec<PathBuf> {
    let folder_key = ItemKey::from_path(&folder.to_string_lossy());
    let Some(fk) = folder_key.as_path().map(str::to_string) else {
        return paths;
    };
    paths
        .into_iter()
        .filter(|p| !pecofence_platform::shell::is_namespace_path(p))
        .filter(|p| {
            let key = ItemKey::from_path(&p.to_string_lossy());
            let Some(k) = key.as_path() else {
                return true;
            };
            if k == fk || fk.starts_with(&format!("{k}\\")) {
                return false;
            }
            p.parent().is_none_or(|parent| {
                ItemKey::from_path(&parent.to_string_lossy()).as_path() != Some(fk.as_str())
            })
        })
        .collect()
}

/// The drag-image badge for a target, as Explorer's folder views describe themselves
/// (`DROPDESCRIPTION`): "移动到 <栅栏>", "复制到 <文件夹>", "在 <标签> 中创建链接". `None`
/// (not allowed) clears the description so the shell shows its default "no" badge.
pub(in crate::fence_window) fn drop_description(
    effect: DropEffect,
    insert: String,
) -> (DropImage, &'static str, String) {
    match effect {
        DropEffect::Move => (
            DropImage::Move,
            pecofence_core::i18n::text("移动到 %1"),
            insert,
        ),
        DropEffect::Copy => (
            DropImage::Copy,
            pecofence_core::i18n::text("复制到 %1"),
            insert,
        ),
        DropEffect::Link => (
            DropImage::Link,
            pecofence_core::i18n::text("在 %1 中创建链接"),
            insert,
        ),
        DropEffect::None => (DropImage::Invalid, "", String::new()),
    }
}

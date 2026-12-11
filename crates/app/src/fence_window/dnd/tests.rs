use super::policy::opens_dropped_files;
use super::*;

#[cfg(test)]
mod launch_tests {
    use super::*;

    fn opens(path: &str, is_folder: bool, target: Option<&str>) -> bool {
        opens_dropped_files(Path::new(path), is_folder, || target.map(str::to_string))
    }

    #[test]
    fn programs_and_shortcuts_to_programs_open_dropped_files() {
        assert!(opens(r"C:\Tools\app.exe", false, None));
        assert!(opens(r"C:\Tools\RUN.CMD", false, None));
        assert!(opens(
            r"C:\Users\u\Desktop\Notepad.lnk",
            false,
            Some(r"%windir%\system32\notepad.exe")
        ));
        assert!(opens(
            r"C:\Users\u\Desktop\Tool.LNK",
            false,
            Some(r"\\server\share\tool.exe")
        ));
    }

    #[test]
    fn documents_folders_and_namespace_targets_do_not() {
        assert!(!opens(r"C:\Docs\report.pdf", false, None));
        assert!(
            !opens(r"C:\Tools\app.exe", true, None),
            "a folder named *.exe"
        );
        assert!(!opens(
            r"C:\Desktop\Report.lnk",
            false,
            Some(r"C:\Docs\report.docx")
        ));
        assert!(!opens(
            r"C:\Desktop\Projects.lnk",
            false,
            Some(r"D:\Projects")
        ));
        assert!(!opens(r"C:\Desktop\Broken.lnk", false, None));
        assert!(!opens(
            r"C:\Desktop\Shell.lnk",
            false,
            Some("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")
        ));
        assert!(!opens(r"C:\Desktop\Site.url", false, None));
        assert!(!opens(
            r"C:\Desktop\Odd.lnk",
            false,
            Some("https://example.com/a.exe")
        ));
    }

    #[test]
    fn a_program_target_never_reports_move() {
        let (copy, link) = (DropEffect::Copy.to_raw(), DropEffect::Link.to_raw());
        assert_eq!(launch_effect(dragdrop::ALL_EFFECTS), DropEffect::Copy);
        assert_eq!(launch_effect(link), DropEffect::Link);
        assert_eq!(launch_effect(copy | link), DropEffect::Copy);
        assert_eq!(launch_effect(DropEffect::Move.to_raw()), DropEffect::None);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use crate::commands::FenceCmd;

    #[test]
    fn modal_drop_requires_the_same_live_target_before_queuing_or_reporting_move() {
        let queue = CommandQueue::new();
        let original = DropCommitIdentity {
            active: ContentId::from_u128(1),
            tab: None,
            folder: Some((ItemId::from_u128(2), PathBuf::from(r"C:\Folder"))),
            launch: None,
            insertion: None,
            self_drop: false,
        };
        let command = || {
            Some(Command::Fence(FenceCmd::MoveItems {
                items: vec![ItemId::from_u128(10)],
                to: original.active,
            }))
        };
        assert_eq!(
            commit_drop(
                command(),
                DropEffect::Move,
                Some(&original),
                || Some(original.clone()),
                &queue
            ),
            DropEffect::Move
        );
        assert!(
            matches!(queue.drain().as_slice(), [Command::Fence(FenceCmd::MoveItems { to, .. })] if *to == original.active)
        );
        // None represents a hidden, retired, removed or inaccessible target after a native callback.
        assert_eq!(
            commit_drop(
                command(),
                DropEffect::Move,
                Some(&original),
                || None,
                &queue
            ),
            DropEffect::None
        );
        assert!(queue.drain().is_empty());
        let mut changed = original.clone();
        changed.folder.as_mut().unwrap().0 = ItemId::from_u128((1 << 96) | 2);
        assert_eq!(
            commit_drop(
                command(),
                DropEffect::Move,
                Some(&original),
                || Some(changed),
                &queue
            ),
            DropEffect::None
        );
        assert!(queue.drain().is_empty());
        let mut renamed = original.clone();
        renamed.folder.as_mut().unwrap().1 = PathBuf::from(r"C:\Renamed");
        assert_eq!(
            commit_drop(
                command(),
                DropEffect::Move,
                Some(&original),
                || Some(renamed),
                &queue
            ),
            DropEffect::None
        );
        assert!(queue.drain().is_empty());
        let mut insertion = original.clone();
        insertion.folder = None;
        insertion.insertion = Some((1, vec![ItemId::from_u128(4), ItemId::from_u128(5)]));
        let mut reordered = insertion.clone();
        reordered.insertion.as_mut().unwrap().1.reverse();
        assert_eq!(
            commit_drop(
                command(),
                DropEffect::Move,
                Some(&insertion),
                || Some(reordered),
                &queue
            ),
            DropEffect::None
        );
        assert!(
            queue.drain().is_empty(),
            "The same slot now has another meaning"
        );
        assert_eq!(
            commit_drop(
                None,
                DropEffect::Move,
                Some(&original),
                || Some(original.clone()),
                &queue
            ),
            DropEffect::None
        );
        assert!(queue.drain().is_empty(), "No Move without an action");
    }
}

use super::*;

fn tree(text: &str) -> Tree {
    let mut tree = Tree::new("");
    let mut edit = TextEdit::new("");
    edit.insert(text);
    tree.observe(&edit, 1);
    tree
}

fn set_time(path: &Path, seconds: u64) {
    let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[test]
fn the_oldest_saved_histories_make_room() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let paths: Vec<PathBuf> = (0..3).map(|i| root.join(format!("note-{i}.md"))).collect();
    for (i, path) in paths.iter().enumerate() {
        save(
            root,
            path,
            &tree(&"words ".repeat(100)),
            &mut Sizes::default(),
        )
        .unwrap();
        set_time(&directory(root, path).join(TREE), 1000 + i as u64);
    }
    let size = fs::metadata(directory(root, &paths[0]).join(TREE))
        .unwrap()
        .len();
    evict(
        root,
        &directory(root, &paths[2]),
        size,
        &mut Sizes::default(),
        size * 2,
    )
    .unwrap();
    let kept: Vec<bool> = paths
        .iter()
        .map(|p| directory(root, p).join(TREE).exists())
        .collect();
    assert_eq!(kept, [false, true, true]);
}

#[test]
fn a_save_after_the_first_walk_still_makes_room() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let paths: Vec<PathBuf> = (0..3).map(|i| root.join(format!("note-{i}.md"))).collect();
    let mut sizes = Sizes::default();
    for (i, path) in paths.iter().enumerate() {
        save(root, path, &tree(&"words ".repeat(100)), &mut sizes).unwrap();
        set_time(&directory(root, path).join(TREE), 1000 + i as u64);
    }
    let size = fs::metadata(directory(root, &paths[0]).join(TREE))
        .unwrap()
        .len();
    let kept = || {
        paths
            .iter()
            .map(|p| directory(root, p).join(TREE).exists())
            .collect::<Vec<_>>()
    };
    let newest = directory(root, &paths[2]);
    // Within the limit, nothing is looked at or removed.
    evict(root, &newest, size, &mut sizes, size * 3).unwrap();
    assert_eq!(kept(), [true, true, true]);
    // The newest grows past what's left, so the oldest makes room.
    let grown = "x".repeat(size as usize * 2);
    fs::write(newest.join(TREE), &grown).unwrap();
    evict(root, &newest, grown.len() as u64, &mut sizes, size * 3).unwrap();
    assert_eq!(kept(), [false, true, true]);
    // A removal the sizes don't hear of costs a walk and removes nothing more.
    forget(&directory(root, &paths[1])).unwrap();
    evict(root, &newest, grown.len() as u64, &mut sizes, size * 2).unwrap();
    assert_eq!(kept(), [false, false, true]);
    // The newest stays even when it is over the limit alone.
    evict(root, &newest, grown.len() as u64, &mut sizes, 1).unwrap();
    assert_eq!(kept(), [false, false, true]);
}

#[test]
#[ignore = "timing probe"]
fn probe_save_among_many_histories() {
    for count in [100, 1000, 5000] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 0..count {
            let folder = root.join(format!("{i:064x}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(TREE), "{}").unwrap();
        }
        let note = root.join("note.md");
        let kept = tree("text");
        let mut sizes = Sizes::default();
        let mut times: Vec<_> = (0..21)
            .map(|_| {
                let start = std::time::Instant::now();
                save(root, &note, &kept, &mut sizes).unwrap();
                start.elapsed()
            })
            .collect();
        let first = times.remove(0);
        times.sort();
        println!(
            "save among {count} histories: first {first:?}, then p50 {:?}",
            times[10]
        );
    }
}

#[test]
fn a_history_too_large_to_keep_leaves_no_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("note.md");
    save(dir.path(), &note, &tree("small"), &mut Sizes::default()).unwrap();
    let mut large = tree("small");
    // Control characters are six bytes each as JSON.
    large.steps[0].change.inserted = "\u{1}".repeat(FILE_BYTES as usize / 6 + 1);
    save(dir.path(), &note, &large, &mut Sizes::default()).unwrap();
    assert!(!directory(dir.path(), &note).join(TREE).exists());
}

#[test]
fn a_note_missing_for_a_month_lets_go_of_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("other.md"), "still here").unwrap();
    let root = dir.path().join("history");
    let note = notes.join("gone.md");
    save(&root, &note, &tree("text"), &mut Sizes::default()).unwrap();
    let kept = directory(&root, &note).join(TREE);
    prune_missing(&root, 1_000).unwrap();
    prune_missing(&root, MISSING_MS).unwrap();
    assert!(kept.exists());
    // Seen again, it waits the whole time over.
    fs::write(&note, "text").unwrap();
    prune_missing(&root, MISSING_MS + 2_000).unwrap();
    fs::remove_file(&note).unwrap();
    prune_missing(&root, MISSING_MS + 3_000).unwrap();
    assert!(kept.exists());
    prune_missing(&root, MISSING_MS * 2 + 3_000).unwrap();
    assert!(!kept.exists());
}

#[test]
fn trashed_and_moved_folders_take_their_notes_histories_with_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("history");
    let (a, b) = (dir.path().join("a/one.md"), dir.path().join("b/one.md"));
    save(&root, &a, &tree("text"), &mut Sizes::default()).unwrap();
    relocate(&root, &dir.path().join("a"), &dir.path().join("b")).unwrap();
    assert!(!directory(&root, &a).join(TREE).exists());
    assert!(directory(&root, &b).join(TREE).exists());
    let mut edit = TextEdit::new("text");
    let mut loaded = Tree::new("text");
    load(&directory(&root, &b), &mut edit, &mut loaded);
    assert_eq!(edit.history_len(), (1, 0));
    trashed(&root, &dir.path().join("b")).unwrap();
    assert!(!directory(&root, &b).join(TREE).exists());
}

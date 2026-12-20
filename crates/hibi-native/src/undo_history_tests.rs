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
        save(root, path, &tree(&"words ".repeat(100))).unwrap();
        set_time(&directory(root, path).join(TREE), 1000 + i as u64);
    }
    let size = fs::metadata(directory(root, &paths[0]).join(TREE))
        .unwrap()
        .len();
    evict(root, &directory(root, &paths[2]), size * 2).unwrap();
    let kept: Vec<bool> = paths
        .iter()
        .map(|p| directory(root, p).join(TREE).exists())
        .collect();
    assert_eq!(kept, [false, true, true]);
}

#[test]
fn a_history_too_large_to_keep_leaves_no_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("note.md");
    save(dir.path(), &note, &tree("small")).unwrap();
    let mut large = tree("small");
    // Control characters are six bytes each as JSON.
    large.steps[0].change.inserted = "\u{1}".repeat(FILE_BYTES as usize / 6 + 1);
    save(dir.path(), &note, &large).unwrap();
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
    save(&root, &note, &tree("text")).unwrap();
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
    save(&root, &a, &tree("text")).unwrap();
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

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::Path;

/// A file or folder below a workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Path from the root with `/` separators. Unique within a scan.
    pub path: String,
    pub name: String,
    pub dir: bool,
}

/// The extensions Hibi opens as documents without addons: Markdown and plain text.
pub fn is_document_name(name: &str) -> bool {
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    ["md", "markdown", "txt"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Lists a workspace like Electron does: documents and every folder, without dotfiles or dot
/// folders (so `.git`), `node_modules` or symbolic links. Entries come folder-first by name,
/// each folder followed by its contents, so the order is stable between scans.
pub fn scan(root: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    walk(root, "", &mut entries, true)?;
    Ok(entries)
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<Entry>, root: bool) -> io::Result<()> {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        // A subfolder that vanished or is unreadable shows as empty. The root must exist.
        Err(err) if !root => {
            let _ = err;
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    let mut children = Vec::new();
    for child in read.flatten() {
        let name = child.file_name().to_string_lossy().into_owned();
        let Ok(kind) = child.file_type() else {
            continue;
        };
        if name.starts_with('.') || name == "node_modules" || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() || (kind.is_file() && is_document_name(&name)) {
            children.push((name, kind.is_dir()));
        }
    }
    children.sort_by(|(a, a_dir), (b, b_dir)| b_dir.cmp(a_dir).then_with(|| natural_cmp(a, b)));
    for (name, is_dir) in children {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        out.push(Entry {
            path: path.clone(),
            name: name.clone(),
            dir: is_dir,
        });
        if is_dir {
            walk(&dir.join(&name), &path, out, false)?;
        }
    }
    Ok(())
}

/// Case-insensitive comparison where digit runs compare as numbers, like `Intl.Collator` with
/// `numeric: true` for the names people write (`note 2` before `note 10`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (x, y) = (run(&mut a), run(&mut b));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(&y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                a.next();
                b.next();
                let (x, y) = (x.to_lowercase().next(), y.to_lowercase().next());
                match x.cmp(&y) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn lists_documents_and_folders_sorted_and_skips_hidden_things() {
        let dir = TempDir::new();
        for (path, text) in [
            ("b.md", ""),
            ("A.md", ""),
            ("note 10.md", ""),
            ("note 2.md", ""),
            ("readme.TXT", ""),
            ("image.png", ""),
            ("noext", ""),
            (".hidden.md", ""),
            (".git/config.md", ""),
            (".obsidian/app.md", ""),
            ("node_modules/pkg/readme.md", ""),
            ("zeta/inner.md", ""),
            ("zeta/deep/leaf.md", ""),
            ("alpha/one.md", ""),
        ] {
            dir.write(path, text);
        }
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("b.md"), dir.path().join("link.md")).unwrap();

        let paths: Vec<_> = scan(dir.path())
            .unwrap()
            .into_iter()
            .map(|e| (e.path, e.dir))
            .collect();
        let expected = [
            ("alpha", true),
            ("alpha/one.md", false),
            ("empty", true),
            ("zeta", true),
            ("zeta/deep", true),
            ("zeta/deep/leaf.md", false),
            ("zeta/inner.md", false),
            ("A.md", false),
            ("b.md", false),
            ("note 2.md", false),
            ("note 10.md", false),
            ("readme.TXT", false),
        ];
        assert_eq!(
            paths,
            expected.map(|(p, d)| (p.to_owned(), d)).to_vec(),
            "folders first, then natural name order, depth first"
        );
    }

    #[test]
    fn a_missing_root_is_an_error_but_a_vanished_subfolder_is_not() {
        let dir = TempDir::new();
        assert!(scan(&dir.path().join("nope")).is_err());
        dir.write("sub/a.md", "");
        assert_eq!(scan(dir.path()).unwrap().len(), 2);
    }

    #[test]
    fn document_names() {
        for name in ["a.md", "a.MD", "a.markdown", "a.txt", "x.y.md"] {
            assert!(is_document_name(name), "{name}");
        }
        for name in ["a", "md", "a.png", "a.mdx", ".md.bak"] {
            assert!(!is_document_name(name), "{name}");
        }
    }
}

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

/// The Pandoc reader for an alternate markup document.
pub fn markup_reader(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "adoc" | "asciidoc" => "asciidoc",
        "creole" => "creole",
        "dj" | "djot" => "djot",
        "mediawiki" | "wiki" => "mediawiki",
        "org" => "org",
        "rst" => "rst",
        "textile" => "textile",
        _ => return None,
    })
}

/// The extensions Hibi opens as documents.
pub fn is_document_name(name: &str) -> bool {
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    ["md", "markdown", "txt", "typ", "tex"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
        || markup_reader(name).is_some()
}

/// Lists a workspace like Electron does: every folder, and documents or with `all` every file.
/// Dotfiles show only with `all`. Dot folders (so `.git`), `node_modules` and symbolic links
/// never do. Entries come folder-first by name,
/// each folder followed by its contents, so the order is stable between scans.
pub fn scan(root: &Path, all: bool) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    walk(root, "", &mut entries, true, all)?;
    Ok(entries)
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<Entry>, root: bool, all: bool) -> io::Result<()> {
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
        let hidden = name.starts_with('.') && (kind.is_dir() || !all);
        if hidden || name == ".DS_Store" || name == "node_modules" || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() || (kind.is_file() && (all || is_document_name(&name))) {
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
            walk(&dir.join(&name), &path, out, false, all)?;
        }
    }
    Ok(())
}

/// Case-insensitive comparison where digit runs compare as numbers, like `Intl.Collator` with
/// `numeric: true` for the names people write (`note 2` before `note 10`).
pub fn natural_cmp(mut a: &str, mut b: &str) -> Ordering {
    /// Splits off the leading digit run and drops its leading zeros.
    fn number<'a>(rest: &mut &'a str) -> &'a str {
        let end = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, tail) = rest.split_at(end);
        *rest = tail;
        digits.trim_start_matches('0')
    }
    loop {
        let (mut left, mut right) = (a.chars(), b.chars());
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (number(&mut a), number(&mut b));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                (a, b) = (left.as_str(), right.as_str());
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

        let paths: Vec<_> = scan(dir.path(), false)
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
        let all = scan(dir.path(), true).unwrap();
        let extra: Vec<_> = all
            .iter()
            .filter(|e| !e.dir && !is_document_name(&e.name))
            .map(|e| e.path.as_str())
            .collect();
        assert_eq!(extra, ["image.png", "noext"]);
        assert!(all.iter().any(|e| e.path == ".hidden.md"));
        assert!(
            all.iter()
                .all(|e| !e.path.contains('/') || !e.path.starts_with('.'))
        );
    }

    #[test]
    fn a_missing_root_is_an_error_but_a_vanished_subfolder_is_not() {
        let dir = TempDir::new();
        assert!(scan(&dir.path().join("nope"), true).is_err());
        dir.write("sub/a.md", "");
        assert_eq!(scan(dir.path(), false).unwrap().len(), 2);
    }

    #[test]
    fn natural_order_at_the_edges() {
        let huge = "9".repeat(100);
        let bigger = format!("1{}", "0".repeat(100));
        let padded = format!("000{huge}");
        for (a, b, order) in [
            ("", "", Ordering::Equal),
            ("", "a", Ordering::Less),
            ("a", "", Ordering::Greater),
            ("note 02", "note 2", Ordering::Equal),
            ("note 02", "note 10", Ordering::Less),
            ("note 2", "note 010", Ordering::Less),
            ("0", "000", Ordering::Equal),
            ("0", "1", Ordering::Less),
            ("a0", "a", Ordering::Greater),
            (&huge, &bigger, Ordering::Less),
            (&bigger, &huge, Ordering::Greater),
            (&padded, &huge, Ordering::Equal),
            ("ÉTÉ 2", "été 10", Ordering::Less),
            ("Straße", "STRAẞE", Ordering::Equal),
            ("日記 9", "日記 10", Ordering::Less),
            ("٣", "3", Ordering::Greater),
            ("a1b2", "A01B10", Ordering::Less),
            ("v1.9", "v1.10", Ordering::Less),
            ("1a", "a1", Ordering::Less),
        ] {
            assert_eq!(natural_cmp(a, b), order, "{a:?} {b:?}");
            assert_eq!(natural_cmp(b, a), order.reverse(), "{b:?} {a:?}");
        }
    }

    #[test]
    fn document_names() {
        for name in [
            "a.md",
            "a.MD",
            "a.markdown",
            "a.txt",
            "a.typ",
            "a.TEX",
            "x.y.md",
            "a.ORG",
            "a.rst",
            "a.adoc",
            "a.dj",
            "a.mediawiki",
            "a.textile",
            "a.creole",
        ] {
            assert!(is_document_name(name), "{name}");
        }
        for name in ["a", "md", "a.png", "a.mdx", ".md.bak"] {
            assert!(!is_document_name(name), "{name}");
        }
    }
}

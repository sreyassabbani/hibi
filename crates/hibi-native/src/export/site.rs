//! A workspace read into the pages of a website: titles, descriptions, rendered articles, their
//! headings and links, and the order they are listed in. [`super::layout`] turns it into files.
//! The rules follow Electron's `addons/documentation/site.ts` and `site/main.tsx`.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::options::ExportOptions;
use super::*;

pub(super) struct Workspace {
    pub root: PathBuf,
    pub title: String,
    pub files: Vec<String>,
    pub drafts: HashMap<String, String>,
    pub pandoc: Option<PathBuf>,
    pub(super) display_math: DisplayMath,
}

pub(super) struct Site {
    /// The site title, or the workspace's name.
    pub name: String,
    /// The workspace folder's own name, which names the folder a website is written to.
    pub workspace: String,
    pub options: ExportOptions,
    pub pages: Vec<Page>,
    /// The navigation tree, folders where the workspace has them.
    pub tree: Vec<Item>,
    /// Pages as the tree lists them, which is what previous and next follow.
    pub order: Vec<usize>,
    pub home: usize,
    /// Links between notes, each pair once.
    pub edges: BTreeSet<(usize, usize)>,
    /// Pages are reached by `#page=…` rather than by their own files.
    pub hashed: bool,
}

pub(super) struct Page {
    pub path: String,
    pub title: String,
    pub description: String,
    /// The article. Links to other pages start with [`ROOT`] unless the site is hashed.
    pub body: String,
    pub headings: Vec<Heading>,
}

pub(super) struct Heading {
    pub depth: u8,
    pub label: String,
    pub anchor: String,
}

pub(super) enum Item {
    Page(usize),
    Folder {
        path: String,
        label: String,
        /// The page a breadcrumb for this folder opens.
        target: Option<usize>,
        children: Vec<Item>,
    },
}

/// Stands for the way from a page's own folder to the site's, filled in when the page is
/// written. Notes can't hold it: it is removed from their text first.
pub(super) const ROOT: char = '\u{1}';

impl Workspace {
    pub fn snapshot(s: &mut State) -> Option<Self> {
        let Some(workspace) = &s.workspace else {
            s.error = Some("Open a workspace to export it.".into());
            return None;
        };
        let root = workspace.root.clone();
        let title = root
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or("Workspace")
            .to_owned();
        let pandoc = typeset::compiler(s, None, Engine::Pandoc).map(|tool| tool.path);
        let display_math = if s
            .ui
            .prefs
            .canonical_workspace_prefs(&root)
            .is_some_and(|prefs| prefs.typst_display_math)
        {
            DisplayMath::Typst(typeset::compiler(s, None, Engine::Typst).map(|tool| tool.path))
        } else {
            DisplayMath::Latex
        };
        let files = s
            .workspace_files()
            .into_iter()
            // Electron leaves hidden files out even when the sidebar lists them.
            .filter(|p| !p.split('/').any(|part| part.starts_with('.')))
            .filter(|p| {
                markdown(p)
                    || extension(p) == "txt"
                    || (pandoc.is_some() && hibi_workspace::markup_reader(p).is_some())
            })
            .collect();
        let drafts = s
            .notes
            .iter()
            .filter_map(|note| {
                let Origin::File(path) = &note.origin else {
                    return None;
                };
                let relative = path.strip_prefix(&root).ok()?.to_str()?;
                note.changed()
                    .then(|| (relative.to_owned(), note.edit.text.clone()))
            })
            .collect();
        Some(Self {
            root,
            title,
            files,
            drafts,
            pandoc,
            display_math,
        })
    }

    /// Renders every page for `options`, which the caller has validated. A protected site is
    /// one page, so it links by hash.
    pub fn build(mut self, options: ExportOptions, protected: bool) -> Result<Site, String> {
        if self.files.is_empty() {
            return Err("This workspace has no notes available for HTML export.".into());
        }
        if !options.home_page.is_empty() && !self.files.contains(&options.home_page) {
            return Err("Choose a home page that exists in this workspace.".into());
        }
        check_paths(&self.files, options.single_file)?;
        let home = home_page(&self.files, &options.home_page);
        let hashed = options.single_file || protected;
        let nav = Rc::new(Navigation {
            pages: self
                .files
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, file)| (file, i))
                .collect(),
            paths: links::Paths::new(self.files.clone()),
            names: self.files.clone(),
            home,
            hashed,
            links: RefCell::default(),
        });
        let renderer = MarkdownHtml::new().map_err(|err| err.to_string())?;
        let parser = hibi_lezer_md::Parser::new().map_err(|err| err.to_string())?;
        let mut size = 0usize;
        let mut pages = Vec::with_capacity(self.files.len());
        for name in &self.files {
            let source = self
                .drafts
                .remove(name)
                .or_else(|| String::from_utf8(read(&self.root, name, MAX_NOTE)?).ok())
                .filter(|source| source.len() <= MAX_NOTE)
                .ok_or_else(|| format!("Couldn’t read {name} as a UTF-8 note under 2 MiB."))?
                .replace(ROOT, "");
            let (title, description) = properties(&parser, &source);
            let converted = self
                .pandoc
                .as_ref()
                .zip(hibi_workspace::markup_reader(name));
            let (source, plain) = if let Some((program, reader)) = converted {
                let rendered = hibi_typeset::pandoc_markdown(program, reader, &source, &|| false)
                    .map_err(|err| format!("{name}: {err}"))?;
                (rendered.replace(ROOT, ""), false)
            } else {
                (source, !markdown(name))
            };
            let links = Links {
                root: Some(self.root.clone()),
                from: name.clone(),
                nav: Some(Rc::clone(&nav)),
                display_math: self.display_math.clone(),
            };
            let body = render(&renderer, &source, plain, links)?;
            let (body, headings) = anchored(&body, hashed);
            let body = decorate(&body);
            size += name.len() + body.len();
            if size > MAX_SITE {
                return Err("Workspace export exceeds 64 MiB.".into());
            }
            let title = title
                .or_else(|| {
                    headings
                        .first()
                        .map(|heading| heading.label.clone())
                        .filter(|label| !label.is_empty())
                })
                .unwrap_or_else(|| stem(name).to_owned());
            let description = description
                .or_else(|| {
                    options
                        .auto_seo
                        .then(|| first_paragraph(&body))
                        .flatten()
                        .map(|text| truncate(&text, 160))
                })
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| options.description.clone());
            pages.push(Page {
                path: name.clone(),
                title: truncate(&title, 200),
                description: truncate(&description, 500),
                body,
                headings,
            });
        }
        let edges = nav
            .links
            .borrow()
            .iter()
            .filter(|(from, to)| from != to && markdown(&self.files[*from]))
            .map(|&(from, to)| (from.min(to), from.max(to)))
            .collect();
        let tree = tree(&pages, home);
        let mut order = Vec::with_capacity(pages.len());
        flatten(&tree, &mut order);
        let name = if options.title.is_empty() {
            self.title.clone()
        } else {
            options.title.clone()
        };
        Ok(Site {
            name,
            workspace: self.title,
            options,
            pages,
            tree,
            order,
            home,
            edges,
            hashed,
        })
    }
}

/// The page a site opens on: the chosen one, a top-level README or index, or the first.
fn home_page(files: &[String], preferred: &str) -> usize {
    files
        .iter()
        .position(|file| file == preferred)
        .or_else(|| {
            files.iter().position(|file| {
                file.eq_ignore_ascii_case("readme.md") || file.eq_ignore_ascii_case("index.md")
            })
        })
        .unwrap_or(0)
}

/// The names Electron refuses, mostly because a static folder could not hold them.
fn check_paths(files: &[String], single_file: bool) -> Result<(), String> {
    let mut seen = HashSet::new();
    for path in files {
        if path.contains(['\\', '\0', ':'])
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err("The workspace contains an invalid export path.".into());
        }
        if single_file {
            continue;
        }
        let unusable = |part: &str| {
            let device = part
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            part.contains(['<', '>', '"', '|', '?', '*'])
                || part.ends_with(['.', ' '])
                || part.chars().any(|c| c < ' ')
                || matches!(device.as_str(), "con" | "prn" | "aux" | "nul")
                || device.len() == 4
                    && (device.starts_with("com") || device.starts_with("lpt"))
                    && device.ends_with(|c: char| c.is_ascii_digit())
        };
        if path.split('/').any(unusable) {
            return Err("Rename files with names that cannot be used in a static export.".into());
        }
        let top = path.split('/').next().unwrap_or_default().to_lowercase();
        if ["index.html", "robots.txt", "sitemap.xml"].contains(&top.as_str()) {
            return Err("Rename top-level index.html, robots.txt, or sitemap.xml documents or folders before a static export.".into());
        }
        if !seen.insert(path.to_lowercase()) {
            return Err(
                "Rename files whose paths differ only in letter case before exporting.".into(),
            );
        }
    }
    Ok(())
}

fn overview(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.eq_ignore_ascii_case("readme.md") || name.eq_ignore_ascii_case("index.md")
}

fn tree(pages: &[Page], home: usize) -> Vec<Item> {
    // Looked up once per folder, so a large workspace isn't searched page by page.
    let mut exact: HashMap<&str, usize> = HashMap::new();
    let mut first_in: HashMap<&str, usize> = HashMap::new();
    for (index, page) in pages.iter().enumerate() {
        exact.entry(&page.path).or_insert(index);
        for (end, _) in page.path.match_indices('/') {
            first_in.entry(&page.path[..end]).or_insert(index);
        }
    }
    // Where each folder sits among its parent's items.
    let mut placed: HashMap<String, usize> = HashMap::new();
    let mut tree = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let parts: Vec<&str> = page.path.split('/').collect();
        let mut items = &mut tree;
        for depth in 1..parts.len() {
            let folder = parts[..depth].join("/");
            let at = placed.get(&folder).copied().unwrap_or_else(|| {
                let named = |name: &str| exact.get(format!("{folder}/{name}").as_str()).copied();
                let overview = named("README.md").or_else(|| named("index.md"));
                placed.insert(folder.clone(), items.len());
                items.push(Item::Folder {
                    label: overview
                        .map_or_else(|| parts[depth - 1].to_owned(), |i| pages[i].title.clone()),
                    target: overview.or_else(|| first_in.get(folder.as_str()).copied()),
                    path: folder.clone(),
                    children: Vec::new(),
                });
                items.len() - 1
            });
            let Item::Folder { children, .. } = &mut items[at] else {
                unreachable!("only folders are matched or pushed here")
            };
            items = children;
        }
        items.push(Item::Page(index));
    }
    // The home page and folder overviews lead their level.
    fn arrange(items: &mut [Item], pages: &[Page], home: usize) {
        items.sort_by_key(
            |item| !matches!(item, Item::Page(i) if *i == home || overview(&pages[*i].path)),
        );
        for item in items {
            if let Item::Folder { children, .. } = item {
                arrange(children, pages, home);
            }
        }
    }
    arrange(&mut tree, pages, home);
    tree
}

fn flatten(items: &[Item], order: &mut Vec<usize>) {
    for item in items {
        match item {
            Item::Page(i) => order.push(*i),
            Item::Folder { children, .. } => flatten(children, order),
        }
    }
}

pub(super) fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}

/// The `title` and `description` the note's properties give.
fn properties(parser: &hibi_lezer_md::Parser, source: &str) -> (Option<String>, Option<String>) {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut lines = source.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return (None, None);
    }
    let mut yaml = String::new();
    let mut closed = false;
    for line in lines {
        if matches!(line.trim_end(), "---" | "...") {
            closed = true;
            break;
        }
        yaml.push_str(line);
    }
    if !closed {
        return (None, None);
    }
    let fields = parser.properties(&yaml).unwrap_or_default();
    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, kind, _)| key == name && kind == "text")
            .map(|(_, _, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    (field("title"), field("description"))
}

fn truncate(text: &str, units: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= units
        })
        .collect()
}

/// The words of rendered HTML. Only the renderer's own tags reach here: a note's HTML is
/// already escaped.
pub(super) fn text_of(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]*>").expect("tag pattern"));
    let text = TAG.replace_all(html, "");
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first paragraph that isn't inside a quote, list or table.
fn first_paragraph(body: &str) -> Option<String> {
    static BLOCK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("</?(blockquote|ul|ol|table|p)[ >]").expect("block pattern"));
    let mut depth = 0usize;
    for found in BLOCK.find_iter(body) {
        let tag = found.as_str();
        let closing = tag.starts_with("</");
        if tag.trim_start_matches(['<', '/']).starts_with('p') {
            if depth == 0 && !closing {
                let rest = &body[found.start()..];
                let text = text_of(&rest[..rest.find("</p>")?]);
                if !text.is_empty() {
                    return Some(text);
                }
            }
        } else if closing {
            depth = depth.saturating_sub(1);
        } else {
            depth += 1;
        }
    }
    None
}

/// Electron's `headingAnchor`.
pub(super) fn heading_anchor(text: &str) -> String {
    static DROP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}\s_-]").expect("anchor pattern"));
    let text = text.trim().to_lowercase();
    words(&DROP.replace_all(&text, ""), "-")
}

/// `.replace(/\s+/g, "-")`, which keeps a run of spaces at either end as one separator.
fn words(text: &str, separator: &str) -> String {
    static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("space pattern"));
    SPACE.replace_all(text, separator).into_owned()
}

/// Electron's `headingAnchors`: each heading's anchor, and the one older exports gave it.
fn heading_anchors(texts: &[&str]) -> Vec<(String, Option<String>)> {
    static DROP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}\s-]").expect("anchor pattern"));
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut reserved: HashMap<String, usize> = HashMap::new();
    let legacy: Vec<String> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let lower = text.to_lowercase();
            let slug = words(DROP.replace_all(&lower, "").trim(), "-");
            let count = seen.entry(slug.clone()).or_default();
            let legacy = if *count == 0 {
                slug
            } else {
                format!("{slug}-{count}")
            };
            *count += 1;
            reserved.entry(legacy.clone()).or_insert(index);
            legacy
        })
        .collect();
    let mut counts: HashMap<String, usize> = HashMap::new();
    texts
        .iter()
        .zip(legacy)
        .enumerate()
        .map(|(index, (text, legacy))| {
            let slug = heading_anchor(text);
            let mut count = counts.get(&slug).copied().unwrap_or(0);
            let mut anchor = if count == 0 {
                slug.clone()
            } else {
                format!("{slug}-{count}")
            };
            while reserved.get(&anchor).is_some_and(|at| *at != index) {
                count += 1;
                anchor = format!("{slug}-{count}");
            }
            counts.insert(slug, count + 1);
            reserved.insert(anchor.clone(), index);
            let kept = (reserved.get(&legacy) == Some(&index)).then_some(legacy);
            (anchor, kept)
        })
        .collect()
}

/// Gives every heading of a rendered article its anchor, as `data-anchor` when pages share one
/// document and as `id` when each has its own.
fn anchored(body: &str, hashed: bool) -> (String, Vec<Heading>) {
    static OPEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("<h([1-6])>").expect("heading pattern"));
    let found: Vec<(usize, usize, u8, String)> = OPEN
        .captures_iter(body)
        .filter_map(|open| {
            let tag = open.get(0)?;
            let depth: u8 = open[1].parse().ok()?;
            let length = body[tag.end()..].find(&format!("</h{depth}>"))?;
            let label = text_of(&body[tag.end()..tag.end() + length]);
            Some((tag.start(), tag.end(), depth, label))
        })
        .collect();
    let labels: Vec<&str> = found.iter().map(|(.., label)| label.as_str()).collect();
    let anchors = heading_anchors(&labels);
    let attribute = if hashed { "data-anchor" } else { "id" };
    let mut out = String::with_capacity(body.len());
    let mut copied = 0;
    let mut headings = Vec::with_capacity(found.len());
    for ((start, end, depth, label), (anchor, legacy)) in found.iter().zip(anchors) {
        out.push_str(&body[copied..*start]);
        out.push_str(&format!("<h{depth} {attribute}=\"{}\">", escape(&anchor)));
        if let Some(legacy) = legacy.filter(|legacy| *legacy != anchor) {
            out.push_str(&format!(
                "<span {attribute}=\"{}\" aria-hidden=\"true\"></span>",
                escape(&legacy)
            ));
        }
        copied = *end;
        headings.push(Heading {
            depth: *depth,
            label: label.clone(),
            anchor,
        });
    }
    out.push_str(&body[copied..]);
    (out, headings)
}

/// Tables scroll on their own, and links that leave the site open beside it.
fn decorate(body: &str) -> String {
    let mut body = body
        .replace(
            "<table>",
            "<div class=\"site-table-scroll\" tabindex=\"0\" role=\"region\" aria-label=\"table\"><table>",
        )
        .replace("</table>", "</table></div>");
    for scheme in ["http:", "https:", "mailto:"] {
        body = body.replace(
            &format!("<a href=\"{scheme}"),
            &format!("<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"{scheme}"),
        );
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_match_electrons() {
        let anchors: Vec<String> = heading_anchors(&[
            "Getting Started",
            "Getting started",
            "C++ & Rust",
            "Café_au lait",
            "Getting Started 1",
        ])
        .into_iter()
        .map(|(anchor, _)| anchor)
        .collect();
        assert_eq!(
            anchors,
            [
                "getting-started",
                "getting-started-1",
                "c-rust",
                "café_au-lait",
                "getting-started-1-1"
            ]
        );
    }

    #[test]
    fn folders_group_pages_and_overviews_lead() {
        let page = |path: &str| Page {
            path: path.into(),
            title: stem(path).into(),
            description: String::new(),
            body: String::new(),
            headings: Vec::new(),
        };
        let pages = [
            "guides/Alpha.md",
            "guides/README.md",
            "About.md",
            "README.md",
        ]
        .map(page);
        let tree = tree(&pages, 3);
        let mut order = Vec::new();
        flatten(&tree, &mut order);
        assert_eq!(order, [3, 1, 0, 2]);
        assert!(
            matches!(&tree[1], Item::Folder { label, target: Some(1), .. } if label == "README")
        );
    }

    /// Each folder's path, label and target, and the pages, in the order shown.
    fn outline(items: &[Item], out: &mut Vec<String>) {
        for item in items {
            match item {
                Item::Page(i) => out.push(i.to_string()),
                Item::Folder {
                    path,
                    label,
                    target,
                    children,
                } => {
                    out.push(format!("{path} {label} {target:?} {{"));
                    outline(children, out);
                    out.push("}".into());
                }
            }
        }
    }

    #[test]
    fn folder_targets_and_order_hold_across_nesting_and_interleaving() {
        let page = |path: &str| Page {
            path: path.into(),
            title: format!("T {path}"),
            description: String::new(),
            body: String::new(),
            headings: Vec::new(),
        };
        let pages = [
            "b/deep/er/x.md",
            "a/z.md",
            "b/c.md",
            "a/index.md",
            "b/deep/index.md",
            "a/README.md",
            "ab/y.md",
            "café/ü.md",
            "a/sub/readme.md",
            "top.md",
            "b/deep/er/y.md",
        ]
        .map(page);
        let mut out = Vec::new();
        outline(&tree(&pages, 9), &mut out);
        assert_eq!(
            out,
            [
                "9",
                "b b Some(0) {",
                "b/deep T b/deep/index.md Some(4) {",
                "4",
                "b/deep/er er Some(0) {",
                "0",
                "10",
                "}",
                "}",
                "2",
                "}",
                // README.md wins over index.md, and the two lead the level in page order.
                "a T a/README.md Some(5) {",
                "3",
                "5",
                "1",
                // Only the two spellings Electron looks for name a folder.
                "a/sub sub Some(8) {",
                "8",
                "}",
                "}",
                "ab ab Some(6) {",
                "6",
                "}",
                "café café Some(7) {",
                "7",
                "}",
            ]
        );
    }

    #[test]
    #[ignore = "timing probe"]
    fn probe_site_tree() {
        let page = |path: String| Page {
            title: path.clone(),
            path,
            description: String::new(),
            body: String::new(),
            headings: Vec::new(),
        };
        for n in [1000, 5000, 20000] {
            let flat: Vec<Page> = (0..n)
                .map(|i| page(format!("f{:04}/n{i}.md", i / 20)))
                .collect();
            let wide: Vec<Page> = (0..n).map(|i| page(format!("f{i:05}/n.md"))).collect();
            let deep: Vec<Page> = (0..n)
                .map(|i| page(format!("a/b/c/d/e/f/g/h/i/j/k/l/{}/n{i}.md", i / 50)))
                .collect();
            for (name, pages) in [("folders of 20", flat), ("one each", wide), ("deep", deep)] {
                let start = std::time::Instant::now();
                let tree = tree(&pages, 0);
                let took = start.elapsed();
                let mut order = Vec::new();
                flatten(&tree, &mut order);
                println!("tree {n} {name}: {took:?} ({})", order.len());
            }
        }
    }

    #[test]
    fn paths_a_static_folder_cannot_hold_are_refused() {
        let check = |files: &[&str], single| {
            check_paths(
                &files.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>(),
                single,
            )
        };
        assert!(check(&["a:b.md"], true).is_err());
        assert!(check(&["what?.md"], true).is_ok());
        assert!(check(&["what?.md"], false).is_err());
        assert!(check(&["aux.md"], false).is_err());
        assert!(check(&["com1.md"], false).is_err());
        assert!(check(&["command.md"], false).is_ok());
        assert!(check(&["robots.txt"], false).is_err());
        assert!(check(&["notes/robots.txt"], false).is_ok());
        assert!(check(&["A.md", "a.md"], false).is_err());
    }
}

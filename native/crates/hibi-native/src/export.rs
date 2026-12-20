//! Export snapshots of the active buffer or workspace without saving the source notes.
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::Read;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hibi_lezer_md::MarkdownHtml;
use rune::{FileDialogOptions, Tx};

use crate::{
    State, links,
    preview::typeset::{self, Engine},
    session::Origin,
};

mod dialog;
mod layout;
mod options;
#[cfg(target_os = "macos")]
mod pdf;
mod protect;
mod site;

pub use dialog::{overlay, scene};

const MAX_NOTE: usize = 2 * 1024 * 1024;
const MAX_IMAGE: usize = 8 * 1024 * 1024;
const MAX_SITE: usize = 64 * 1024 * 1024;
const PDF_WAKE: rune::WakeKey = rune::WakeKey::new(0x4849_4258);
const STYLE: &str = include_str!("export/style.css");

enum Done {
    Written,
    Pdf { path: PathBuf, html: String },
    /// A website from the export dialog, with what to say if its options weren't kept.
    Site { unsaved: Option<String> },
}

#[derive(Default)]
pub struct Export {
    /// The open "Export workspace" dialog.
    pub dialog: Option<Box<dialog::Form>>,
    /// The Application Support folder, where Electron keeps the options the two apps share.
    /// Unset in tests unless they give a temporary one, so nothing is read or written there.
    pub support: Option<PathBuf>,
    worker: Option<Receiver<Result<Done, String>>>,
    #[cfg(target_os = "macos")]
    printing: Option<pdf::Print>,
}

impl Export {
    fn pending(&self) -> bool {
        self.worker.is_some() || {
            #[cfg(target_os = "macos")]
            {
                self.printing.is_some()
            }
            #[cfg(not(target_os = "macos"))]
            {
                false
            }
        }
    }
}

fn save(
    s: &mut State,
    tx: &mut Tx,
    kind: &'static str,
    ext: &'static str,
    name: String,
    export: impl FnOnce(PathBuf) -> Result<Done, String> + Send + 'static,
) {
    if s.export.pending() {
        return;
    }
    let opts = FileDialogOptions {
        title: format!("Export as {kind}"),
        file_name: Some(format!("{name}.{ext}")),
        confirm_label: Some("Export".into()),
        ..Default::default()
    }
    .filter(kind, &[ext]);
    tx.save_file(opts, move |s: &mut State, answer, _| match answer {
        Ok(Some(path)) if !s.export.pending() => {
            start_worker(s, move || export(path));
        }
        Ok(_) => {}
        Err(err) => s.error = Some(format!("Couldn’t open the export picker. {err}")),
    });
}

fn start_worker(s: &mut State, export: impl FnOnce() -> Result<Done, String> + Send + 'static) {
    let (send, result) = mpsc::channel();
    s.export.worker = Some(result);
    let wake = s.waker.clone();
    std::thread::spawn(move || {
        let _ = send.send(export());
        if let Some(wake) = wake {
            wake();
        }
    });
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(print) = &mut s.export.printing {
        match print.poll(now) {
            None => tx.wake_at_key(PDF_WAKE, now + 0.025),
            Some(result) => {
                s.export.printing = None;
                s.error = result.err();
                return true;
            }
        }
        return false;
    }
    let Some(worker) = &s.export.worker else {
        return false;
    };
    let result = match worker.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Err("The export worker stopped.".into()),
    };
    s.export.worker = None;
    // The dialog that started a website export stays to show why it failed.
    let result = match (result, &mut s.export.dialog) {
        (Err(err), Some(form)) if form.busy => {
            form.busy = false;
            form.error = Some(err);
            return true;
        }
        (result, _) => result,
    };
    match result {
        Ok(Done::Written) => s.error = None,
        Ok(Done::Site { unsaved }) => {
            s.export.dialog = None;
            s.error = unsaved;
            s.focus_active(tx);
        }
        Ok(Done::Pdf { path, html }) => {
            #[cfg(target_os = "macos")]
            match pdf::Print::start(path, &html, now) {
                Ok(print) => {
                    s.export.printing = Some(print);
                    tx.wake_at_key(PDF_WAKE, now + 0.025);
                }
                Err(err) => s.error = Some(err),
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (path, html, now, tx);
                s.error = Some("PDF export is unavailable on this platform.".into());
            }
        }
        Err(err) => s.error = Some(format!("Couldn’t export. {err}")),
    }
    true
}

pub fn workspace(s: &mut State, _: &mut Tx) {
    dialog::open(s, None);
}

pub fn static_workspace(s: &mut State, _: &mut Tx) {
    dialog::open(s, Some(false));
}

pub fn note_pdf(s: &mut State, tx: &mut Tx) {
    let Some(i) = s.active_note() else { return };
    let note = &s.notes[i];
    let title = Path::new(&note.title)
        .file_stem()
        .and_then(|p| p.to_str())
        .unwrap_or(&note.title)
        .to_owned();
    let source = note.edit.text.clone();
    let path = match &note.origin {
        Origin::File(path) => Some(path.clone()),
        _ => None,
    };
    let root = path
        .as_ref()
        .and_then(|p| {
            s.workspace
                .as_ref()
                .map(|workspace| &workspace.root)
                .filter(|root| p.starts_with(root))
                .map(PathBuf::as_path)
                .or_else(|| p.parent())
        })
        .map(Path::to_owned);
    let from = path
        .as_ref()
        .zip(root.as_ref())
        .and_then(|(p, root)| p.strip_prefix(root).ok())
        .and_then(Path::to_str)
        .unwrap_or(&note.title)
        .to_owned();
    let pandoc = hibi_workspace::markup_reader(&note.title);
    let mut conversion = None;
    if let Some(engine) = note.engine() {
        let Some(tool) = typeset::compiler(s, Some(i), engine) else {
            typeset::open_setup(s, tx);
            return;
        };
        let project = typeset::project(s, i);
        match engine {
            Engine::Pandoc => conversion = pandoc.map(|reader| (tool.path, reader)),
            Engine::Typst | Engine::Latex => {
                save(s, tx, "PDF", "pdf", title, move |path| {
                    let bytes = if engine == Engine::Typst {
                        hibi_typeset::typst_pdf(&tool.path, &source, &project)?
                    } else {
                        hibi_typeset::latex_pdf(&tool.path, &source, &project, MAX_SITE, &|| false)?
                    };
                    hibi_workspace::write_atomic_bytes(&path, &bytes)
                        .map_err(|err| err.to_string())?;
                    Ok(Done::Written)
                });
                return;
            }
        }
    }
    let plain = extension(&note.title) == "txt";
    save(s, tx, "PDF", "pdf", title.clone(), move |path| {
        let source = match conversion {
            Some((program, reader)) => {
                hibi_typeset::pandoc_markdown(&program, reader, &source, &|| false)?
            }
            None => source,
        };
        let renderer = MarkdownHtml::new().map_err(|err| err.to_string())?;
        let options = Links {
            root,
            from,
            nav: None,
        };
        let body = render(&renderer, &source, plain, options)?;
        Ok(Done::Pdf {
            path,
            html: document(&title, &format!("<main>{body}</main>")),
        })
    });
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn markdown(path: &str) -> bool {
    matches!(extension(path).as_str(), "md" | "markdown")
}

fn checked_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let path = root.join(relative);
    let actual = path.canonicalize().ok()?;
    (actual == path && actual.starts_with(root) && actual.is_file()).then_some(actual)
}

fn read(root: &Path, rel: &str, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(checked_file(root, rel)?)
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

struct Navigation {
    pages: HashMap<String, usize>,
    paths: links::Paths,
    names: Vec<String>,
    home: usize,
    /// Pages are reached by `#page=…` rather than by their own files.
    hashed: bool,
    /// Each link from one page to another, as page indexes.
    links: RefCell<BTreeSet<(usize, usize)>>,
}

struct Links {
    root: Option<PathBuf>,
    from: String,
    nav: Option<Rc<Navigation>>,
}

impl Links {
    fn resolve(&self, kind: &str, value: &str) -> Option<String> {
        if matches!(kind, "inlineMath" | "blockMath") {
            return export_math(kind == "blockMath", value);
        }
        if kind == "image" {
            let path = links::local_path(&self.from, value)?;
            let mime = match extension(&path).as_str() {
                "png" => "png",
                "jpeg" | "jpg" => "jpeg",
                "gif" => "gif",
                "webp" => "webp",
                _ => return None,
            };
            return Some(format!(
                "data:image/{mime};base64,{}",
                STANDARD.encode(read(self.root.as_deref()?, &path, MAX_IMAGE)?)
            ));
        }
        if kind == "link"
            && (value.starts_with("https://")
                || value.starts_with("http://")
                || value.starts_with("mailto:"))
        {
            return Some(value.to_owned());
        }
        let nav = self.nav.as_ref()?;
        let from = *nav.pages.get(&self.from)?;
        let fragment = value.split_once('#').map(|(_, fragment)| fragment);
        let decoded = || fragment.and_then(links::decode_percent).unwrap_or_default();
        if kind == "link" && value.starts_with('#') {
            // A heading of this page. It needs no file name where the page has its own.
            let anchor = decoded();
            return Some(match nav.hashed {
                true => page_href(&self.from, from == nav.home, &anchor, true),
                false => format!("#{}", layout::encode_uri_component(&anchor)),
            });
        }
        let (target, anchor) = if kind == "wiki" {
            // `[[Note#Heading]]` names a heading by its text.
            let heading = fragment.and_then(|path| path.rsplit('#').next());
            (
                nav.paths.wiki(&self.from, value)?,
                heading.map(site::heading_anchor).unwrap_or_default(),
            )
        } else {
            let target = nav.paths.local(&self.from, value).or_else(|| {
                // A link to a folder opens its overview.
                let folder = links::local_path(&self.from, value)?;
                ["README.md", "index.md"].iter().find_map(|name| {
                    let overview = format!("{folder}/{name}");
                    nav.paths.files.get(&overview).map(String::as_str)
                })
            })?;
            (target, decoded())
        };
        let to = *nav.pages.get(target)?;
        nav.links.borrow_mut().insert((from, to));
        Some(page_href(&nav.names[to], to == nav.home, &anchor, nav.hashed))
    }
}

/// Where a link to a page goes: its `#page=…` or, from a folder, its route below the site's.
fn page_href(path: &str, home: bool, anchor: &str, hashed: bool) -> String {
    if hashed {
        let mut href = format!("#page={}", layout::encode_form(path));
        if !anchor.is_empty() {
            href.push_str("&anchor=");
            href.push_str(&layout::encode_form(anchor));
        }
        return href;
    }
    let mut href = site::ROOT.to_string();
    if !home {
        href.push_str(&layout::page_route(path));
    }
    if !anchor.is_empty() {
        href.push('#');
        href.push_str(&layout::encode_uri_component(anchor));
    }
    href
}

fn export_math(block: bool, latex: &str) -> Option<String> {
    use hibi_typeset::{Style, formula_svg};
    let style = if block { Style::Display } else { Style::Inline };
    let svg = formula_svg(latex, style, 14.67, [38, 38, 48]).ok()?;
    if svg.svg.len() > MAX_IMAGE || !svg.width.is_finite() || !svg.height.is_finite() {
        return None;
    }
    let data = STANDARD.encode(svg.svg);
    let alt = escape(latex);
    let width = svg.width.ceil();
    let height = svg.height.ceil();
    let offset = svg.descent;
    let image = format!(
        r#"<img src="data:image/svg+xml;base64,{data}" width="{width}" height="{height}" alt="{alt}" style="vertical-align:-{offset:.2}px">"#
    );
    Some(if block {
        format!("<div class=\"math-block\">{image}</div>")
    } else {
        image
    })
}

fn escape(source: &str) -> String {
    source
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render(
    renderer: &MarkdownHtml,
    source: &str,
    plain: bool,
    options: Links,
) -> Result<String, String> {
    if plain {
        return Ok(format!("<pre>{}</pre>", escape(source)));
    }
    let name = options.from.clone();
    renderer
        .render(source, move |kind, value| {
            options.resolve(&kind, &value).unwrap_or_default()
        })
        .map_err(|err| format!("Couldn’t render {name}. {err}"))
}

/// The page a PDF is printed from.
fn document(title: &str, body: &str) -> String {
    let title = escape(title);
    format!(
        r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{title}</title><style>{STYLE}</style>{body}</html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_in_exports_uses_the_native_typesetter() {
        let renderer = MarkdownHtml::new().unwrap();
        let body = render(
            &renderer,
            "Inline $x^2$.\n\n$$\ny^2\n$$\n",
            false,
            Links {
                root: None,
                from: "Math.md".into(),
                nav: None,
            },
        )
        .unwrap();
        assert!(body.contains("alt=\"x^2\""));
        assert!(body.contains("<div class=\"math-block\">"));
        assert!(body.matches("data:image/svg+xml;base64,").count() >= 2);
    }

    #[test]
    fn workspace_export_uses_drafts_embeds_images_and_rewrites_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("notes")).unwrap();
        std::fs::write(root.join("README.md"), "Saved").unwrap();
        std::fs::write(root.join("notes/Two.md"), "## Second").unwrap();
        std::fs::write(root.join("sample.png"), b"image fixture").unwrap();
        let export = site::Workspace {
            root,
            title: "Workspace & notes".into(),
            files: vec!["notes/Two.md".into(), "README.md".into()],
            drafts: HashMap::from([(
                "README.md".into(),
                "---\nsecret: omitted\n---\n# Unsaved\n\n[[Two]] and ![Photo](sample.png)\n\n<script>raw</script>\n\n[bad](javascript:bad())".into(),
            )]),
            pandoc: None,
        };
        let result = export.render().unwrap().standalone();
        assert!(result.contains("<h1>Unsaved</h1>"));
        assert!(result.contains("<a href=\"#page=1\">Two</a>"));
        assert!(result.contains("data:image/png;base64,aW1hZ2UgZml4dHVyZQ=="));
        assert!(result.contains("<title>Workspace &amp; notes</title>"));
        assert!(!result.contains("secret") && !result.contains("<script>raw"));
        assert!(!result.contains("javascript:bad"));
    }
}

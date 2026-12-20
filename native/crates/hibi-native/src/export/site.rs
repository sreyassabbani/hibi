//! The standalone and static workspace exports share one article renderer.
use std::fmt::Write as _;

use super::*;

pub(super) struct Workspace {
    pub root: PathBuf,
    pub title: String,
    pub files: Vec<String>,
    pub drafts: HashMap<String, String>,
    pub pandoc: Option<PathBuf>,
}

pub(super) struct Site {
    title: String,
    pages: Vec<Page>,
}

struct Page {
    name: String,
    body: String,
}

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
        let files = s
            .workspace_files()
            .into_iter()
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
        })
    }

    pub fn render(self) -> Result<Site, String> {
        self.render_as(false)
    }

    pub fn render_static(self) -> Result<Site, String> {
        self.render_as(true)
    }

    fn render_as(mut self, static_folder: bool) -> Result<Site, String> {
        if self.files.is_empty() {
            return Err("This workspace has no notes available for HTML export.".into());
        }
        self.files.sort_by_key(|p| {
            (
                !matches!(p.to_ascii_lowercase().as_str(), "readme.md" | "index.md"),
                p.clone(),
            )
        });
        let paths = links::Paths::new(self.files.clone());
        let pages = self
            .files
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, file)| (file, i))
            .collect();
        let nav = Rc::new(Navigation {
            pages,
            paths,
            static_folder,
        });
        let renderer = MarkdownHtml::new().map_err(|err| err.to_string())?;
        let mut size = 0usize;
        let mut pages = Vec::with_capacity(self.files.len());
        for name in self.files {
            let source = self
                .drafts
                .remove(&name)
                .or_else(|| String::from_utf8(read(&self.root, &name, MAX_NOTE)?).ok())
                .filter(|source| source.len() <= MAX_NOTE)
                .ok_or_else(|| format!("Couldn’t read {name} as a UTF-8 note under 2 MiB."))?;
            let options = Links {
                root: Some(self.root.clone()),
                from: name.clone(),
                nav: Some(Rc::clone(&nav)),
            };
            let converted = self
                .pandoc
                .as_ref()
                .zip(hibi_workspace::markup_reader(&name));
            let (source, plain) = if let Some((program, reader)) = converted {
                let rendered = hibi_typeset::pandoc_markdown(program, reader, &source, &|| false)
                    .map_err(|err| format!("{name}: {err}"))?;
                (rendered, false)
            } else {
                (source, !markdown(&name))
            };
            let body = render(&renderer, &source, plain, options)?;
            size += name.len() + body.len();
            if size > MAX_SITE {
                return Err("Workspace export exceeds 64 MiB.".into());
            }
            pages.push(Page { name, body });
        }
        Ok(Site {
            title: self.title,
            pages,
        })
    }
}

impl Site {
    pub fn standalone(self) -> String {
        let nav = self.nav(|i, _| format!("#page={i}"), None);
        let mut body = String::from("<main>");
        for (i, page) in self.pages.into_iter().enumerate() {
            let hidden = if i == 0 { "" } else { " hidden" };
            let _ = write!(
                body,
                "<article id=\"page-{i}\"{hidden}>{}</article>",
                page.body
            );
        }
        document(&self.title, &format!("{nav}{body}</main>"), true)
    }

    fn nav(&self, href: impl Fn(usize, &str) -> String, active: Option<usize>) -> String {
        let mut nav = format!("<nav aria-label=\"Notes\"><h1>{}</h1>", escape(&self.title));
        for (i, page) in self.pages.iter().enumerate() {
            let current = if active == Some(i) {
                " aria-current=\"page\""
            } else {
                ""
            };
            let _ = write!(
                nav,
                "<a href=\"{}\"{current}>{}</a>",
                escape(&href(i, &page.name)),
                escape(&page.name)
            );
        }
        nav.push_str("</nav>");
        nav
    }

    pub fn write_static(self, parent: &Path) -> Result<PathBuf, String> {
        let parent = parent.canonicalize().map_err(|err| err.to_string())?;
        let name = self.title.chars().take(60).collect::<String>();
        // A new, unique directory for each export. TempDir removes incomplete outputs on failure.
        let output = tempfile::Builder::new()
            .prefix(&format!("{name}-site-"))
            .tempdir_in(parent)
            .map_err(|err| err.to_string())?;
        let root = output.path();
        std::fs::write(root.join("site.css"), STYLE).map_err(|err| err.to_string())?;
        let mut bytes = STYLE.len();
        for (i, page) in self.pages.iter().enumerate() {
            let url = route(&page.name, i);
            let path = root.join(url);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            let nav = self.nav(
                |target, name| relative(&page.name, i, name, target),
                Some(i),
            );
            let css = format!("{}site.css", "../".repeat(depth(&page.name, i)));
            let title = if i == 0 {
                self.title.as_str()
            } else {
                &page.name
            };
            let body = format!(
                r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'self' file: 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{}</title><link rel="stylesheet" href="{css}">
{nav}<main><article>{}</article></main></html>"#,
                escape(title),
                page.body,
            );
            bytes += body.len();
            if bytes > MAX_SITE {
                return Err("Workspace export exceeds 64 MiB.".into());
            }
            std::fs::write(path, body).map_err(|err| err.to_string())?;
        }
        Ok(output.keep())
    }
}

fn route(file: &str, page: usize) -> PathBuf {
    if page == 0 {
        "index.html".into()
    } else {
        Path::new("notes").join(file).join("index.html")
    }
}

fn depth(file: &str, page: usize) -> usize {
    if page == 0 {
        0
    } else {
        file.split('/').count() + 1
    }
}

pub(super) fn relative(from: &str, from_page: usize, to: &str, to_page: usize) -> String {
    let mut url = "../".repeat(depth(from, from_page));
    // Encode each byte that would have another meaning in a URL. Slashes come from Path.
    let route = route(to, to_page);
    for b in route.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            url.push(char::from(b));
        } else {
            let _ = write!(url, "%{b:02X}");
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_site_uses_separate_pages_and_relative_links_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("notes")).unwrap();
        std::fs::write(root.join("README.md"), "# Home\n\n[[Other & café.md]]").unwrap();
        std::fs::write(root.join("notes/Other & café.md"), "# Other\n\n[[README]]").unwrap();
        let render = || {
            Workspace {
                root: root.clone(),
                title: "Garden".into(),
                files: vec!["notes/Other & café.md".into(), "README.md".into()],
                drafts: HashMap::new(),
                pandoc: None,
            }
            .render_static()
            .unwrap()
            .write_static(&root)
            .unwrap()
        };
        let export = render();
        let home = std::fs::read_to_string(export.join("index.html")).unwrap();
        let other =
            std::fs::read_to_string(export.join("notes/notes/Other & café.md/index.html")).unwrap();
        assert!(home.contains(
            "<a href=\"notes/notes/Other%20%26%20caf%C3%A9.md/index.html\">Other &amp; café.md</a>"
        ));
        assert!(other.contains("href=\"../../../index.html\">README</a>"));
        assert!(other.contains("href=\"../../../site.css\""));
        assert!(export.join("site.css").exists());
        assert_ne!(export, render());
    }
}

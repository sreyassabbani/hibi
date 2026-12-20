//! The files of a website: the page every visitor sees, its `<head>`, styles and data, and the
//! robots and sitemap files. What goes in the head, how pages are addressed and what a protected
//! site may show follow Electron's `addons/documentation/site.ts`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use hibi_theme::{Appearance, Colorscheme, Mode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::site::{Item, Page, ROOT, Site, stem, text_of};
use super::*;

const BASE_CSS: &str = include_str!("site.css");
const SCRIPT: &str = include_str!("site.js");
const ASSETS: &str = "hibi-assets";
/// Past this much repeated sidebar, a folder's pages share one through `nav.js`.
const SHARED_NAVIGATION: usize = 4 * 1024 * 1024;

/// One file of a website, at a path below its folder.
pub(super) type Output = (String, String);

impl Site {
    /// The whole site in one HTML file, which is how it is written when `singleFile` is on.
    pub fn single(&self, password: &str) -> Result<String, String> {
        let locked = self.locked(password)?;
        let canonical = self.options.url.clone();
        let styles = format!(
            "<style>{}</style>{}",
            safe_style(&base_css()),
            if locked {
                String::new()
            } else {
                format!(
                    "<style id=\"site-overrides\">{}</style>",
                    safe_style(&self.custom_css())
                )
            }
        );
        let (body, data) = if locked {
            (
                unlock_form(),
                super::protect::encrypt(&self.payload().to_string(), password)?,
            )
        } else {
            let pages: Vec<usize> = (0..self.pages.len()).collect();
            (self.body(&pages, "./", true), self.config(None, false))
        };
        let hash = base64_sha256(SCRIPT);
        let scripts = format!(
            "<script id=\"workspace-data\" type=\"application/json\">{}</script><script>{SCRIPT}</script>",
            site_json(&data)
        );
        let csp = format!(
            "default-src 'none'; img-src data:; font-src data:; style-src 'unsafe-inline'; script-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'"
        );
        let html = self.document(
            Some(&self.pages[self.home]),
            &canonical,
            locked,
            "./",
            &csp,
            &styles,
            &body,
            &scripts,
        );
        if html.len() > MAX_SITE {
            return Err("Workspace export exceeds 64 MiB.".into());
        }
        Ok(html)
    }

    /// The files of a static folder. A protected one is a single page with its content sealed.
    pub fn folder(&self, password: &str) -> Result<Vec<Output>, String> {
        let locked = self.locked(password)?;
        let assets = self.assets(locked);
        let mut files: Vec<Output> = vec![
            (format!("{assets}/site.js"), SCRIPT.to_owned()),
            (format!("{assets}/site.css"), base_css()),
        ];
        let csp = "default-src 'none'; img-src data: 'self' file:; font-src data:; style-src 'self' file: 'unsafe-inline'; script-src 'self' file:; base-uri 'none'; form-action 'none'";
        let shell = |page: Option<&Page>, canonical: &str, prefix: &str, body: &str, data: &str| {
            let mut styles =
                format!("<link rel=\"stylesheet\" href=\"{prefix}{assets}/site.css\">");
            if !locked {
                let _ = write!(
                    styles,
                    "<link id=\"site-overrides\" rel=\"stylesheet\" href=\"{prefix}{assets}/custom.css\">"
                );
            }
            let scripts = format!("{data}<script src=\"{prefix}{assets}/site.js\" defer></script>");
            self.document(
                page, canonical, locked, prefix, csp, &styles, body, &scripts,
            )
        };
        if locked {
            let record = super::protect::encrypt(&self.payload().to_string(), password)?;
            files.push((
                format!("{assets}/workspace.js"),
                format!("window.__HIBI_WORKSPACE__={};", site_json(&record)),
            ));
            let data = format!("<script src=\"./{assets}/workspace.js\" defer></script>");
            files.push((
                "index.html".into(),
                shell(None, "", "./", &unlock_form(), &data),
            ));
            files.push(("robots.txt".into(), "User-agent: *\nDisallow: /\n".into()));
            return Ok(files);
        }
        files.push((format!("{assets}/custom.css"), self.custom_css()));
        let search: Vec<Value> = self
            .pages
            .iter()
            .map(|page| {
                let headings: Vec<Value> = page
                    .headings
                    .iter()
                    .filter(|heading| heading.depth > 1 && !heading.label.is_empty())
                    .map(|heading| json!([heading.anchor, heading.label]))
                    .collect();
                json!({
                    "p": page.path,
                    "t": page.title,
                    "x": format!("{} {}", page.path, text_of(&page.body)),
                    "h": headings,
                })
            })
            .collect();
        files.push((
            format!("{assets}/data.js"),
            format!(
                "window.__HIBI_SITE__={};",
                site_json(&json!({ "search": search, "graph": self.graph() }))
            ),
        ));
        // Addresses in a shared sidebar start at the site's folder.
        let mut navigation = String::new();
        self.navigation(&self.tree, usize::MAX, "./", &mut navigation);
        let shared = navigation.len().saturating_mul(self.pages.len()) > SHARED_NAVIGATION;
        if shared {
            files.push((
                format!("{assets}/nav.js"),
                format!("window.__HIBI_NAV__={};", site_json(&navigation.into())),
            ));
        }
        let data = |page: usize| {
            let mut data = format!(
                "<script id=\"workspace-data\" type=\"application/json\">{}</script>",
                site_json(&self.config(Some(page), true))
            );
            if shared && page != self.home {
                let prefix = "../".repeat(self.pages[page].path.split('/').count());
                let _ = write!(
                    data,
                    "<script src=\"{prefix}{assets}/nav.js\" defer></script>"
                );
            }
            data
        };
        let base = &self.options.url;
        let canonical = |index: usize| match base.is_empty() {
            true => String::new(),
            false if index == self.home => base.clone(),
            false => format!("{base}{}", page_route(&self.pages[index].path)),
        };
        let home = self.body(&[self.home], "./", true);
        files.push((
            "index.html".into(),
            shell(
                Some(&self.pages[self.home]),
                &canonical(self.home),
                "./",
                &home,
                &data(self.home),
            ),
        ));
        let mut bytes = 0;
        for (index, page) in self.pages.iter().enumerate() {
            let prefix = "../".repeat(page.path.split('/').count());
            // The home page always lists everything, so it can be read without scripts.
            let body = self.body(&[index], &prefix, !shared || index == self.home);
            let html = shell(Some(page), &canonical(index), &prefix, &body, &data(index));
            bytes += html.len();
            if bytes > MAX_SITE {
                return Err("Workspace export exceeds 64 MiB.".into());
            }
            files.push((format!("{}/index.html", page.path), html));
        }
        let indexing = self.options.indexing;
        let robots = if !indexing {
            "User-agent: *\nDisallow: /\n".to_owned()
        } else {
            let sitemap = if base.is_empty() {
                String::new()
            } else {
                format!("Sitemap: {base}sitemap.xml\n")
            };
            format!("User-agent: *\nAllow: /\n{sitemap}")
        };
        files.push(("robots.txt".into(), robots));
        if indexing && !base.is_empty() {
            let urls: String = std::iter::once(base.clone())
                .chain(
                    (0..self.pages.len())
                        .filter(|&i| i != self.home)
                        .map(canonical),
                )
                .map(|url| format!("<url><loc>{}</loc></url>", escape(&url)))
                .collect();
            files.push((
                "sitemap.xml".into(),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{urls}</urlset>"
                ),
            ));
        }
        Ok(files)
    }

    /// Writes the static folder as a new `<name>-site` directory inside `parent`, numbered if
    /// that name is taken. Nothing already there is touched, and a failed export is removed.
    pub fn write_folder(&self, parent: &Path, password: &str) -> Result<PathBuf, String> {
        let files = self.folder(password)?;
        let parent = parent.canonicalize().map_err(|err| err.to_string())?;
        let mut name: String = self
            .workspace
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " ._-".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .take(80)
            .collect();
        name.truncate(name.trim_end_matches(['.', ' ']).len());
        if name.is_empty() {
            name = "workspace".into();
        }
        let mut suffix = 1;
        let root = loop {
            let root = parent.join(match suffix {
                1 => format!("{name}-site"),
                n => format!("{name}-site-{n}"),
            });
            match std::fs::create_dir(&root) {
                Ok(()) => break root,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => suffix += 1,
                Err(err) => return Err(err.to_string()),
            }
        };
        let write = || -> std::io::Result<()> {
            for (path, text) in &files {
                let path = root.join(path);
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, text)?;
            }
            Ok(())
        };
        match write() {
            Ok(()) => Ok(root),
            Err(err) => {
                let _ = std::fs::remove_dir_all(&root);
                Err(err.to_string())
            }
        }
    }

    fn locked(&self, password: &str) -> Result<bool, String> {
        if self.options.password_protected && password.is_empty() {
            return Err("Enter the password for this export.".into());
        }
        let locked = !password.is_empty();
        if locked && !self.hashed {
            return Err("A protected site links by hash.".into());
        }
        Ok(locked)
    }

    /// Where a folder keeps its own files: a name no note's folder has.
    fn assets(&self, locked: bool) -> String {
        let mut assets = ASSETS.to_owned();
        // A protected folder holds no page files, and its names must say nothing about them.
        while !locked
            && self.pages.iter().any(|page| {
                page.path
                    .split('/')
                    .next()
                    .is_some_and(|root| root.eq_ignore_ascii_case(&assets))
            })
        {
            assets.push_str("-site");
        }
        assets
    }

    fn picker(&self) -> bool {
        !self.options.lock_theme && !self.options.password_protected
    }

    /// What the script needs to know. `page` is the one a folder's file shows.
    fn config(&self, page: Option<usize>, folder: bool) -> Value {
        let options = &self.options;
        let mut config = json!({
            "name": self.name,
            "storageKey": format!(
                "hibi-site-colorscheme:{}",
                if options.url.is_empty() { &self.name } else { &options.url }
            ),
            "routing": if self.hashed { "hash" } else { "paths" },
            "home": self.pages[self.home].path,
            "picker": self.picker(),
            "theme": {
                "mode": options.theme.mode.id(),
                "light": self.scheme(Appearance::Light).id,
                "dark": self.scheme(Appearance::Dark).id,
            },
        });
        if folder {
            config["page"] = page.map(|i| self.pages[i].path.clone()).into();
            config["data"] = format!("{}/data.js", self.assets(false)).into();
        }
        if self.picker() {
            config["schemes"] = hibi_theme::BUNDLED
                .iter()
                .map(|scheme| {
                    let mode = match scheme.appearance {
                        Appearance::Light => "light",
                        Appearance::Dark => "dark",
                    };
                    json!([scheme.id, scheme.name, mode])
                })
                .collect();
        }
        if options.graph {
            config["graph"] = if folder { true.into() } else { self.graph() };
        }
        config
    }

    fn graph(&self) -> Value {
        if !self.options.graph {
            return Value::Null;
        }
        let nodes: Vec<Value> = self
            .pages
            .iter()
            .map(|page| json!({ "id": page.path, "label": stem(&page.path) }))
            .collect();
        let edges: Vec<Value> = self.edges.iter().map(|(a, b)| json!([a, b])).collect();
        json!({ "nodes": nodes, "edges": edges })
    }

    /// Everything a protected page reveals once its password opens it.
    fn payload(&self) -> Value {
        let pages: Vec<usize> = (0..self.pages.len()).collect();
        json!({
            "title": format!("{} · {}", self.pages[self.home].title, self.name),
            "language": self.options.language,
            "favicon": self.options.favicon,
            "css": self.custom_css(),
            "html": self.body(&pages, "./", true),
            "config": self.config(None, false),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn document(
        &self,
        page: Option<&Page>,
        canonical: &str,
        locked: bool,
        prefix: &str,
        csp: &str,
        styles: &str,
        body: &str,
        scripts: &str,
    ) -> String {
        // A protected page says nothing of the site it holds, not even its language.
        let language = if locked { "en" } else { &self.options.language };
        format!(
            "<!doctype html>\n<html lang=\"{}\">\n<head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">{}<meta name=\"hibi-root\" content=\"{prefix}\">{styles}</head>\n<body><div id=\"root\">{body}</div>{scripts}</body></html>\n",
            escape(language),
            self.head(page, canonical, locked),
        )
    }

    /// Electron's `siteHead`.
    fn head(&self, page: Option<&Page>, canonical: &str, locked: bool) -> String {
        let options = &self.options;
        let hidden = |value: &str| {
            if locked {
                String::new()
            } else {
                value.to_owned()
            }
        };
        let title = if locked {
            "Protected site".into()
        } else {
            page.map_or_else(
                || self.name.clone(),
                |page| format!("{} · {}", page.title, self.name),
            )
        };
        let description = hidden(
            page.map(|page| page.description.as_str())
                .filter(|text| !text.is_empty())
                .unwrap_or(&options.description),
        );
        let canonical = hidden(canonical);
        let image = hidden(&options.social_image);
        let robots = if locked || !options.indexing {
            "noindex, nofollow"
        } else {
            "index, follow"
        };
        let mut head = format!("<title>{}</title>", escape(&title));
        let mut meta = |kind: &str, name: &str, value: &str| {
            if !value.is_empty() {
                let _ = write!(
                    head,
                    "<meta {kind}=\"{name}\" content=\"{}\">",
                    escape(value)
                );
            }
        };
        meta("name", "description", &description);
        meta("name", "author", &hidden(&options.author));
        meta("name", "robots", robots);
        meta("property", "og:title", &title);
        meta("property", "og:description", &description);
        meta("property", "og:type", "website");
        meta("property", "og:site_name", &hidden(&self.name));
        meta("property", "og:url", &canonical);
        meta("property", "og:image", &image);
        meta(
            "name",
            "twitter:card",
            if image.is_empty() {
                "summary"
            } else {
                "summary_large_image"
            },
        );
        meta("name", "twitter:title", &title);
        meta("name", "twitter:description", &description);
        meta("name", "twitter:image", &image);
        if !canonical.is_empty() {
            let _ = write!(
                head,
                "<link rel=\"canonical\" href=\"{}\">",
                escape(&canonical)
            );
        }
        if !locked && !options.favicon.is_empty() {
            let _ = write!(
                head,
                "<link rel=\"icon\" href=\"{}\">",
                escape(&options.favicon)
            );
        }
        if !locked && options.auto_seo && !canonical.is_empty() {
            let _ = write!(
                head,
                "<script type=\"application/ld+json\">{}</script>",
                site_json(&json!({
                    "@context": "https://schema.org",
                    "@type": "WebPage",
                    "name": title,
                    "description": description,
                    "url": canonical,
                    "isPartOf": { "@type": "WebSite", "name": self.name, "url": options.url },
                }))
            );
        }
        head
    }

    fn scheme(&self, appearance: Appearance) -> &'static Colorscheme {
        hibi_theme::colorscheme_for(appearance, self.options.theme.get(appearance)).unwrap_or_else(
            || {
                let id = match appearance {
                    Appearance::Light => hibi_theme::DEFAULT_LIGHT,
                    Appearance::Dark => "hibi-dark",
                };
                hibi_theme::colorscheme(id).expect("Hibi's own schemes are bundled")
            },
        )
    }

    /// The colours, then the CSS overrides, which win because the colours sit in a layer.
    fn custom_css(&self) -> String {
        let (light, dark) = (
            self.scheme(Appearance::Light),
            self.scheme(Appearance::Dark),
        );
        let root = |scheme: &Colorscheme| format!(":root{{{}}}", variables(scheme));
        let mut theme = match self.options.theme.mode {
            Mode::System => format!(
                "{}@media(prefers-color-scheme:dark){{{}}}",
                root(light),
                root(dark)
            ),
            Mode::Light => root(light),
            Mode::Dark => root(dark),
        };
        let mut used = vec![light, dark];
        if self.picker() {
            used = hibi_theme::BUNDLED.iter().collect();
            for scheme in &used {
                let _ = write!(
                    theme,
                    ":root[data-scheme=\"{}\"]{{{}}}",
                    scheme.id,
                    variables(scheme)
                );
            }
        }
        // Third-party palettes come with their licences.
        let mut licences = BTreeSet::new();
        for scheme in used.iter().filter(|scheme| scheme.license.name != "Hibi") {
            licences.insert(scheme.license.text);
        }
        let licences: String = licences
            .into_iter()
            .map(|text| format!("/*\n{}\n*/\n", text.replace("*/", "* /")))
            .collect();
        format!(
            "{licences}@layer hibi-theme {{{theme}}}\n{}",
            self.options.css
        )
    }

    /// The page: header, sidebar and the documents in `shown`, linked from a file whose way
    /// to the site's folder is `prefix`.
    fn body(&self, shown: &[usize], prefix: &str, listed: bool) -> String {
        let options = &self.options;
        let first = if shown.contains(&self.home) {
            self.home
        } else {
            shown.first().copied().unwrap_or(self.home)
        };
        let mut out = format!(
            "<div class=\"documentation-site\" data-width=\"{}\" data-sidebar=\"true\"><header class=\"site-header\">",
            if options.wide { "wide" } else { "normal" }
        );
        out.push_str(&button(
            "site-toggle",
            "Toggle navigation",
            PANEL_ICON,
            " aria-expanded=\"true\"",
        ));
        for &i in shown {
            let _ = write!(
                out,
                "<nav class=\"site-breadcrumbs\" aria-label=\"Breadcrumbs\" data-page=\"{}\"{}>{}</nav>",
                escape(&self.pages[i].path),
                if i == first { "" } else { " hidden" },
                self.breadcrumbs(i, prefix),
            );
        }
        let _ = write!(
            out,
            "<button type=\"button\" class=\"site-search\" aria-label=\"Search documentation\" hidden>{SEARCH_ICON}<span class=\"site-search-label\">Search documentation</span><kbd>⌘K</kbd></button>"
        );
        if options.graph {
            out.push_str(&button("site-graph-open", "Open graph", GRAPH_ICON, ""));
        }
        if self.picker() {
            out.push_str(&button("site-theme", "Color scheme", PALETTE_ICON, ""));
        }
        out.push_str("</header><div class=\"site-layout\"><button type=\"button\" class=\"site-nav-scrim\" aria-label=\"Close navigation\" tabindex=\"-1\"></button><nav class=\"site-sidebar\" aria-label=\"Documentation navigation\">");
        if listed {
            self.navigation(&self.tree, first, prefix, &mut out);
        }
        out.push_str("</nav><main class=\"site-content\" aria-label=\"Documentation\">");
        for &i in shown {
            self.page(i, i == first, prefix, &mut out);
        }
        if self.hashed {
            out.push_str("<div class=\"site-missing\" hidden><h1>Page not found</h1></div>");
        }
        out.push_str("</main></div></div>");
        out
    }

    /// The address of a page, and of a heading in it, from a file at `prefix`.
    fn href(&self, page: usize, anchor: &str, prefix: &str) -> String {
        super::page_href(
            &self.pages[page].path,
            page == self.home,
            anchor,
            self.hashed,
        )
        .replace(ROOT, prefix)
    }

    fn breadcrumbs(&self, page: usize, prefix: &str) -> String {
        let mark = if self.options.logo.is_empty() {
            FOLDER_ICON.to_owned()
        } else {
            format!(
                "<img class=\"site-logo\" src=\"{}\" alt=\"\">",
                escape(&self.options.logo)
            )
        };
        let mut crumbs = format!(
            "<ol><li><a href=\"{}\">{mark}<span>{}</span></a></li>",
            escape(&self.href(self.home, "", prefix)),
            escape(&self.name)
        );
        let path = &self.pages[page].path;
        let parts: Vec<&str> = path.split('/').collect();
        let mut items = &self.tree;
        for depth in 1..parts.len() {
            let wanted = parts[..depth].join("/");
            let Some((label, target, children)) = items.iter().find_map(|item| match item {
                Item::Folder {
                    path,
                    label,
                    target,
                    children,
                } if *path == wanted => Some((label, target, children)),
                _ => None,
            }) else {
                break;
            };
            match target {
                Some(target) => {
                    let _ = write!(
                        crumbs,
                        "<li><a href=\"{}\">{}</a></li>",
                        escape(&self.href(*target, "", prefix)),
                        escape(label)
                    );
                }
                None => {
                    let _ = write!(crumbs, "<li><span>{}</span></li>", escape(label));
                }
            }
            items = children;
        }
        let _ = write!(
            crumbs,
            "<li aria-current=\"page\"><span>{}</span></li></ol>",
            escape(&self.pages[page].title)
        );
        crumbs
    }

    fn navigation(&self, items: &[Item], current: usize, prefix: &str, out: &mut String) {
        out.push_str("<ul>");
        for item in items {
            match item {
                Item::Page(i) => {
                    let _ = write!(
                        out,
                        "<li><a data-nav=\"{}\" href=\"{}\"{}>{}</a></li>",
                        escape(&self.pages[*i].path),
                        escape(&self.href(*i, "", prefix)),
                        if *i == current {
                            " aria-current=\"page\""
                        } else {
                            ""
                        },
                        escape(&self.pages[*i].title),
                    );
                }
                Item::Folder {
                    label, children, ..
                } => {
                    let _ = write!(
                        out,
                        "<li><details open><summary>{}</summary>",
                        escape(label)
                    );
                    self.navigation(children, current, prefix, out);
                    out.push_str("</details></li>");
                }
            }
        }
        out.push_str("</ul>");
    }

    fn page(&self, index: usize, visible: bool, prefix: &str, out: &mut String) {
        let page = &self.pages[index];
        let options = &self.options;
        let outline: String = page
            .headings
            .iter()
            .filter(|heading| heading.depth > 1 && !heading.label.is_empty())
            .map(|heading| {
                format!(
                    "<a href=\"{}\" data-heading=\"{}\" style=\"--heading-indent:{}px\">{}</a>",
                    escape(&if self.hashed {
                        self.href(index, &heading.anchor, prefix)
                    } else {
                        format!("#{}", encode_uri_component(&heading.anchor))
                    }),
                    escape(&heading.anchor),
                    heading.depth.saturating_sub(2) * 12,
                    escape(&heading.label),
                )
            })
            .collect();
        let outline = (options.outline && !outline.is_empty()).then_some(outline);
        let _ = write!(
            out,
            "<div class=\"site-document-layout\" data-page=\"{}\" data-title=\"{}\"{}><div class=\"site-reading\">",
            escape(&page.path),
            escape(&page.title),
            if visible { "" } else { " hidden" },
        );
        if let Some(outline) = &outline {
            let _ = write!(
                out,
                "<details class=\"site-outline-mobile\"><summary>On this page</summary><nav aria-label=\"On this page\">{outline}</nav></details>"
            );
        }
        let _ = write!(
            out,
            "<article class=\"site-article\">{}</article>",
            page.body.replace(ROOT, prefix)
        );
        if options.pagination
            && let Some(at) = self.order.iter().position(|&i| i == index)
        {
            let previous = at.checked_sub(1).map(|at| self.order[at]);
            let next = self.order.get(at + 1).copied();
            if previous.is_some() || next.is_some() {
                out.push_str("<nav class=\"site-pagination\" aria-label=\"Page navigation\">");
                for (target, class, label) in [
                    (previous, "site-previous", "← Previous"),
                    (next, "site-next", "Next →"),
                ] {
                    match target {
                        Some(target) => {
                            let _ = write!(
                                out,
                                "<a class=\"{class}\" href=\"{}\"><span>{label}</span><strong>{}</strong></a>",
                                escape(&self.href(target, "", prefix)),
                                escape(&self.pages[target].title),
                            );
                        }
                        None => out.push_str("<span></span>"),
                    }
                }
                out.push_str("</nav>");
            }
        }
        if !options.footer.is_empty() {
            let _ = write!(
                out,
                "<footer class=\"site-footer\">{}</footer>",
                escape(&options.footer)
            );
        }
        out.push_str("</div>");
        if let Some(outline) = outline {
            let _ = write!(
                out,
                "<aside class=\"site-outline\"><p>On this page</p><nav aria-label=\"On this page\">{outline}</nav></aside>"
            );
        }
        out.push_str("</div>");
    }
}

/// `encodeURIComponent`.
pub(super) fn encode_uri_component(text: &str) -> String {
    encode(text, b"-_.!~*'()", false)
}

/// What `URLSearchParams` writes for a value.
pub(super) fn encode_form(text: &str) -> String {
    encode(text, b"*-._", true)
}

fn encode(text: &str, keep: &[u8], plus: bool) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep.contains(&byte) {
            out.push(char::from(byte));
        } else if plus && byte == b' ' {
            out.push('+');
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Electron's `pageRoute`: the folder a page's file sits in, as a URL path.
pub(super) fn page_route(path: &str) -> String {
    let parts: Vec<String> = path.split('/').map(encode_uri_component).collect();
    parts.join("/") + "/"
}

/// JSON that can sit inside a `<script>` element.
fn site_json(value: &Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// CSS that can sit inside a `<style>` element.
fn safe_style(css: &str) -> String {
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut copied = 0;
    for (at, _) in lower.match_indices("</style") {
        out.push_str(&css[copied..at]);
        out.push_str("<\\/");
        copied = at + 2;
    }
    out.push_str(&css[copied..]);
    out
}

fn base64_sha256(text: &str) -> String {
    STANDARD.encode(Sha256::digest(text.as_bytes()))
}

/// Geist, as Electron bundles it into its sites, then the site's own styles.
fn base_css() -> String {
    let face = |family: &str, bytes: &[u8]| {
        format!(
            "@font-face{{font-family:\"{family}\";src:url(data:font/ttf;base64,{}) format(\"truetype\");font-weight:100 900;font-display:swap}}\n",
            STANDARD.encode(bytes)
        )
    };
    format!(
        "/*\n{}\n*/\n{}{}{BASE_CSS}",
        include_str!("../../../../assets/fonts/Geist-OFL.txt").replace("*/", "* /"),
        face("Geist", crate::GEIST),
        face("Geist Mono", crate::GEIST_MONO),
    )
}

fn variables(scheme: &Colorscheme) -> String {
    let c = &scheme.colors;
    let mode = match scheme.appearance {
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    };
    // Formulas are drawn once, in dark ink, as pictures.
    let math = match scheme.appearance {
        Appearance::Light => "none",
        Appearance::Dark => "invert(1) hue-rotate(180deg)",
    };
    let mut out = format!("color-scheme:{mode};--math-filter:{math}");
    for (name, color) in [
        ("background", c.background),
        ("surface", c.surface),
        ("sidebar", c.sidebar),
        ("ink", c.ink),
        ("muted", c.muted),
        ("accent", c.accent),
        ("border", c.border),
        ("overlay", c.overlay),
        ("hover", c.hover),
        ("active", c.active),
        ("selection", c.selection),
        ("selection-ink", c.selection_ink),
        ("caret", c.caret),
        ("code-background", c.code_background),
        ("code-ink", c.code_ink),
        ("syntax-heading", c.syntax_heading),
        ("syntax-link", c.syntax_link),
        ("syntax-code", c.syntax_code),
        ("syntax-meta", c.syntax_meta),
        ("syntax-quote", c.syntax_quote),
        ("syntax-strong", c.syntax_strong),
        ("syntax-emphasis", c.syntax_emphasis),
        ("syntax-keyword", c.syntax_keyword),
        ("syntax-string", c.syntax_string),
        ("syntax-number", c.syntax_number),
        ("syntax-comment", c.syntax_comment),
        ("syntax-type", c.syntax_type),
        ("syntax-function", c.syntax_function),
        ("syntax-variable", c.syntax_variable),
        ("syntax-operator", c.syntax_operator),
        ("status-success", c.status_success),
        ("status-warning", c.status_warning),
        ("status-danger", c.status_danger),
        ("status-info", c.status_info),
    ] {
        let _ = write!(out, ";--{name}:#{:06x}", color.rgb());
        if color.a != u8::MAX {
            let _ = write!(out, "{:02x}", color.a);
        }
    }
    out
}

fn unlock_form() -> String {
    format!(
        "<main class=\"site-unlock\"><form id=\"site-unlock\">{LOCK_ICON}<h1>Protected site</h1><label for=\"site-password\">Password</label><input id=\"site-password\" type=\"password\" required autocomplete=\"current-password\" autofocus><p id=\"site-unlock-error\" role=\"alert\"></p><button type=\"submit\">Unlock</button></form><noscript>Enable JavaScript to unlock this site.</noscript></main>"
    )
}

/// A header button the script shows: without it there is nothing for it to do.
fn button(class: &str, label: &str, icon: &str, extra: &str) -> String {
    format!(
        "<button type=\"button\" class=\"site-icon {class}\" aria-label=\"{label}\" title=\"{label}\"{extra} hidden>{icon}</button>"
    )
}

/// Lucide icons (ISC licence, `assets/Lucide-LICENSE.txt`).
macro_rules! lucide {
    ($paths:literal) => {
        concat!(
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">",
            $paths,
            "</svg>"
        )
    };
}

const PANEL_ICON: &str =
    lucide!("<rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\"/><path d=\"M9 3v18\"/>");
const SEARCH_ICON: &str =
    lucide!("<circle cx=\"11\" cy=\"11\" r=\"8\"/><path d=\"m21 21-4.3-4.3\"/>");
const FOLDER_ICON: &str = lucide!(
    "<path d=\"M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z\"/>"
);
const GRAPH_ICON: &str = lucide!(
    "<rect x=\"16\" y=\"16\" width=\"6\" height=\"6\" rx=\"1\"/><rect x=\"2\" y=\"16\" width=\"6\" height=\"6\" rx=\"1\"/><rect x=\"9\" y=\"2\" width=\"6\" height=\"6\" rx=\"1\"/><path d=\"M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3\"/><path d=\"M12 12V8\"/>"
);
const PALETTE_ICON: &str = lucide!(
    "<circle cx=\"13.5\" cy=\"6.5\" r=\".5\"/><circle cx=\"17.5\" cy=\"10.5\" r=\".5\"/><circle cx=\"8.5\" cy=\"7.5\" r=\".5\"/><circle cx=\"6.5\" cy=\"12.5\" r=\".5\"/><path d=\"M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.9 0 1.6-.7 1.6-1.7 0-.4-.2-.8-.4-1.1-.3-.3-.4-.7-.4-1.1a1.6 1.6 0 0 1 1.7-1.7h2c3 0 5.5-2.5 5.5-5.6C22 6 17.5 2 12 2z\"/>"
);
const LOCK_ICON: &str = lucide!(
    "<circle cx=\"12\" cy=\"16\" r=\"1\"/><rect x=\"3\" y=\"10\" width=\"18\" height=\"12\" rx=\"2\"/><path d=\"M7 10V7a5 5 0 0 1 10 0v3\"/>"
);

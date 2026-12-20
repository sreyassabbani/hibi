//! Site options and where they are kept. The names, defaults, limits and messages are Electron's
//! (`addons/documentation/options.ts` and `saved-options.ts`), and so is the file: its addon
//! storage (`main/addon-storage.ts`), so both apps share one configuration per workspace.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hibi_theme::{Appearance, Mode};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const OWNER: &str = "documentation";
const KEY: &str = "export-options";
const VERSION: u64 = 1;
const VALUE_LIMIT: usize = 10 * 1024 * 1024;
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
pub const CSS_LIMIT: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    pub light: String,
    pub dark: String,
}

impl Theme {
    pub fn get(&self, appearance: Appearance) -> &str {
        match appearance {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            light: hibi_theme::DEFAULT_LIGHT.into(),
            dark: "hibi-dark".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    pub single_file: bool,
    pub title: String,
    pub description: String,
    pub author: String,
    pub language: String,
    pub url: String,
    pub social_image: String,
    pub logo: String,
    pub favicon: String,
    pub auto_seo: bool,
    pub indexing: bool,
    pub graph: bool,
    pub lock_theme: bool,
    pub password_protected: bool,
    pub theme: Theme,
    pub css: String,
    /// Workspace path of the landing page. Empty uses README, index, or the first page.
    pub home_page: String,
    pub footer: String,
    pub wide: bool,
    pub outline: bool,
    pub pagination: bool,
    /// Electron's choice of addon contributions. Native has none, but keeps them.
    pub addons: Map<String, Value>,
}

impl ExportOptions {
    /// Electron's `exportOptions`: whatever is missing or of the wrong type takes its default.
    pub fn new(value: &Value, title: &str, theme: &Theme) -> Self {
        let text = |key: &str, fallback: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or(fallback)
                .to_owned()
        };
        // `!== false` and `=== true`.
        let on = |key: &str| value.get(key) != Some(&Value::Bool(false));
        let off = |key: &str| value.get(key) == Some(&Value::Bool(true));
        let theme = match value.get("theme").filter(|theme| !theme.is_null()) {
            Some(saved) => theme_preferences(saved),
            None => theme.clone(),
        };
        Self {
            single_file: on("singleFile"),
            title: text("title", title),
            description: text("description", ""),
            author: text("author", ""),
            language: text("language", "en"),
            url: text("url", ""),
            social_image: text("socialImage", ""),
            logo: text("logo", ""),
            favicon: text("favicon", ""),
            auto_seo: on("autoSeo"),
            indexing: on("indexing"),
            graph: on("graph"),
            lock_theme: off("lockTheme"),
            password_protected: off("passwordProtected"),
            theme,
            css: text("css", ""),
            home_page: text("homePage", ""),
            footer: text("footer", ""),
            wide: value.get("contentWidth").and_then(Value::as_str) == Some("wide"),
            outline: on("outline"),
            pagination: on("pagination"),
            addons: value
                .get("addons")
                .and_then(Value::as_object)
                .map(|addons| {
                    addons
                        .iter()
                        .filter(|(_, on)| on.is_boolean())
                        .map(|(id, on)| (id.clone(), on.clone()))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Electron's `validateExportOptions`. Returns the options with the site URL tidied.
    pub fn validate(mut self) -> Result<Self, String> {
        let long = [
            (&self.title, 500),
            (&self.description, 500),
            (&self.author, 500),
            (&self.language, 500),
            (&self.footer, 500),
            (&self.url, 2048),
            (&self.social_image, 2048),
            (&self.home_page, 2048),
        ];
        if long.iter().any(|(text, max)| length(text) > *max) {
            return Err("Shorten the site details before exporting.".into());
        }
        if !language(&self.language) {
            return Err("Use a language code such as en or en-US.".into());
        }
        if !self.url.is_empty() {
            let mut url = WebUrl::parse(&self.url)?;
            url.query.clear();
            url.fragment.clear();
            if !self.single_file && !url.path.ends_with('/') {
                url.path.push('/');
            }
            self.url = url.href();
        }
        if !self.social_image.is_empty() {
            WebUrl::parse(&self.social_image)?;
        }
        if [&self.logo, &self.favicon]
            .iter()
            .any(|image| !image.is_empty() && !data_image(image))
        {
            return Err("Choose a supported image for the logo or favicon.".into());
        }
        let id = |id: &str| {
            id.len() <= 48
                && id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if self.addons.len() > 100 || !self.addons.keys().all(|key| id(key)) {
            return Err("Choose valid site addons.".into());
        }
        if length(&self.css) > CSS_LIMIT {
            return Err("Keep CSS overrides below 128 KB.".into());
        }
        Ok(self)
    }

    /// The keys Hibi writes, laid over `base` so that keys it doesn't know stay.
    fn merge(&self, base: &mut Map<String, Value>) {
        let mut set = |key: &str, value: Value| {
            base.insert(key.into(), value);
        };
        set("singleFile", self.single_file.into());
        set("title", self.title.clone().into());
        set("description", self.description.clone().into());
        set("author", self.author.clone().into());
        set("language", self.language.clone().into());
        set("url", self.url.clone().into());
        set("socialImage", self.social_image.clone().into());
        set("logo", self.logo.clone().into());
        set("favicon", self.favicon.clone().into());
        set("css", self.css.clone().into());
        set("autoSeo", self.auto_seo.into());
        set("indexing", self.indexing.into());
        set("graph", self.graph.into());
        set("lockTheme", self.lock_theme.into());
        set("passwordProtected", self.password_protected.into());
        set("homePage", self.home_page.clone().into());
        set("footer", self.footer.clone().into());
        set(
            "contentWidth",
            if self.wide { "wide" } else { "normal" }.into(),
        );
        set("outline", self.outline.into());
        set("pagination", self.pagination.into());
        set("addons", Value::Object(self.addons.clone()));
        let theme = base
            .entry("theme")
            .or_insert_with(|| Value::Object(Map::new()));
        if !theme.is_object() {
            *theme = Value::Object(Map::new());
        }
        let theme = theme.as_object_mut().expect("just made an object");
        theme.insert("mode".into(), self.theme.mode.id().into());
        theme.insert("light".into(), self.theme.light.clone().into());
        theme.insert("dark".into(), self.theme.dark.clone().into());
    }
}

/// JavaScript's `string.length`, which Electron's limits count.
pub fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

fn theme_preferences(value: &Value) -> Theme {
    let id = |key: &str, fallback: String| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| {
                id.len() <= 128
                    && id.starts_with(|c: char| c.is_ascii_lowercase())
                    && id.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-')
                    })
            })
            .map_or(fallback, str::to_owned)
    };
    let defaults = Theme::default();
    Theme {
        mode: match value.get("mode").and_then(Value::as_str) {
            Some("light") => Mode::Light,
            Some("dark") => Mode::Dark,
            _ => Mode::System,
        },
        light: id("light", defaults.light),
        dark: id("dark", defaults.dark),
    }
}

fn language(code: &str) -> bool {
    let mut parts = code.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (2..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// `data:image/…;base64,` for the formats a logo or favicon may be.
pub fn data_image(value: &str) -> bool {
    let Some((kind, data)) = value
        .get(..11)
        .filter(|head| head.eq_ignore_ascii_case("data:image/"))
        .and_then(|_| value[11..].split_once(','))
    else {
        return false;
    };
    let kind = kind.to_ascii_lowercase();
    kind.strip_suffix(";base64")
        .is_some_and(|kind| ["png", "jpeg", "gif", "webp", "avif", "svg+xml"].contains(&kind))
        && !data.is_empty()
        && data
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// An `http` or `https` address, parsed as far as the export needs.
pub struct WebUrl {
    origin: String,
    pub path: String,
    query: String,
    fragment: String,
}

impl WebUrl {
    pub fn parse(value: &str) -> Result<Self, String> {
        let complete = || "Use a complete HTTP or HTTPS URL.".to_owned();
        let value = value.trim_matches(|c: char| c <= ' ');
        let (scheme, rest) = value.split_once("://").ok_or_else(complete)?;
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https") {
            return Err("Use a complete HTTP or HTTPS URL without credentials.".into());
        }
        let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
        let (authority, rest) = rest.split_at(end);
        if authority.contains('@') {
            return Err("Use a complete HTTP or HTTPS URL without credentials.".into());
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => (host, Some(port)),
            _ => (authority, None),
        };
        let bad = |c: char| c <= ' ' || c == '\u{7f}' || "\"#%/<>?\\^`{|}".contains(c);
        if host.is_empty() || host.contains(bad) {
            return Err(complete());
        }
        let port = match port {
            None | Some("") => None,
            Some(port) => Some(port.parse::<u16>().map_err(|_| complete())?),
        };
        let default = if scheme == "http" { 80 } else { 443 };
        let port = port
            .filter(|port| *port != default)
            .map_or(String::new(), |port| format!(":{port}"));
        let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let path = path.replace('\\', "/");
        Ok(Self {
            origin: format!("{scheme}://{}{port}", host.to_lowercase()),
            path: encode_path(if path.is_empty() { "/" } else { &path }),
            query: encode_path(query),
            fragment: encode_path(fragment),
        })
    }

    pub fn href(&self) -> String {
        let mut href = format!("{}{}", self.origin, self.path);
        for (mark, part) in [('?', &self.query), ('#', &self.fragment)] {
            if !part.is_empty() {
                href.push(mark);
                href.push_str(part);
            }
        }
        href
    }
}

/// Escapes what a URL may not hold as it is, leaving escapes already there alone.
fn encode_path(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        if byte <= b' ' || byte >= 0x7f || b"\"<>`{}".contains(&byte) {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push(char::from(byte));
        }
    }
    out
}

/// What the stored copy held, for the dialog.
#[derive(Debug)]
pub struct Loaded {
    pub options: ExportOptions,
    /// Set when the stored copy is shown as defaults and must stay as it is.
    pub warning: Option<&'static str>,
    /// Whether any options were saved for this workspace.
    pub saved: bool,
}

enum Problem {
    Unavailable,
    Version,
    Unreadable,
}

impl Problem {
    fn warning(self) -> &'static str {
        match self {
            Self::Unavailable => {
                "Saved export options are unavailable. Defaults are shown, and stored options will not be changed."
            }
            Self::Version => {
                "Saved export options use a different version. Defaults are shown, and stored options will not be changed."
            }
            Self::Unreadable => {
                "Saved export options could not be read. Defaults are shown, and stored options will not be changed."
            }
        }
    }
}

/// One workspace's file in Electron's addon storage.
#[derive(Clone, Debug)]
pub struct Store {
    pub file: PathBuf,
    /// Electron's `addons.json` beside it, which says whether Graph is on.
    addons: PathBuf,
}

impl Store {
    /// `support` is the Application Support folder and `root` the canonical workspace folder.
    /// Of the stable and development apps, the one that saved this workspace's options last
    /// wins. With neither, the stable app's folder.
    pub fn locate(support: &Path, root: &Path) -> Option<Self> {
        let id = hex(&Sha256::digest(root.to_str()?.as_bytes()));
        let file = |app: &str| {
            support
                .join(app)
                .join("addon-storage/workspace")
                .join(&id)
                .join(format!("{OWNER}.json"))
        };
        let apps = ["hibi", "hibi-dev"];
        let app = apps
            .iter()
            .filter_map(|app| Some((fs::symlink_metadata(file(app)).ok()?.modified().ok()?, app)))
            .max()
            .map(|(_, app)| *app)
            .or_else(|| apps.into_iter().find(|app| support.join(app).is_dir()))
            .unwrap_or("hibi");
        Some(Self {
            file: file(app),
            addons: support.join(app).join("addons.json"),
        })
    }

    /// Whether Electron's Graph addon is on. `None` when Electron never saved its addons.
    pub fn graph_enabled(&self) -> Option<bool> {
        let text = fs::read_to_string(&self.addons).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        Some(value.get("graph") == Some(&Value::Bool(true)))
    }

    /// The whole file, checked as Electron checks it. `None` when there is none yet.
    fn read(&self) -> Result<Option<Map<String, Value>>, Problem> {
        let details = match fs::symlink_metadata(&self.file) {
            Ok(details) => details,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Problem::Unavailable),
        };
        if !details.is_file() || details.len() > FILE_LIMIT {
            return Err(Problem::Unavailable);
        }
        let text = fs::read_to_string(&self.file).map_err(|_| Problem::Unavailable)?;
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&text) else {
            return Err(Problem::Unavailable);
        };
        if root.get("format").and_then(Value::as_u64) != Some(1) {
            return Err(Problem::Unavailable);
        }
        let Some(entries) = root.get("entries").and_then(Value::as_object) else {
            return Err(Problem::Unavailable);
        };
        let positive = |entry: &Value, key| entry.get(key).and_then(Value::as_u64) > Some(0);
        if entries.values().any(|entry| {
            !positive(entry, "version")
                || !positive(entry, "revision")
                || entry.get("value").is_none()
        }) {
            return Err(Problem::Unavailable);
        }
        Ok(Some(root))
    }

    /// Electron's `loadExportOptions`, without the move from its old `localStorage` copy.
    pub fn load(&self, name: &str, theme: &Theme) -> Loaded {
        let fallback = |warning, saved| Loaded {
            options: ExportOptions::new(&Value::Null, name, theme),
            warning,
            saved,
        };
        let entry = match self.read() {
            Ok(root) => match root.and_then(|root| root.get("entries")?.get(KEY).cloned()) {
                Some(entry) => entry,
                None => return fallback(None, false),
            },
            Err(problem) => return fallback(Some(problem.warning()), true),
        };
        if entry["version"].as_u64() != Some(VERSION) {
            return fallback(Some(Problem::Version.warning()), true);
        }
        match stored(&entry["value"], name, theme) {
            Some(options) => Loaded {
                options,
                warning: None,
                saved: true,
            },
            None => fallback(Some(Problem::Unreadable.warning()), true),
        }
    }

    /// Writes `options` over the stored copy, as it is now on disk, keeping every other key.
    /// A copy that can't be read is left alone.
    pub fn save(&self, options: &ExportOptions) -> Result<(), String> {
        let unreadable = || "The saved copy could not be read.".to_owned();
        let mut root = self.read().map_err(|_| unreadable())?.unwrap_or_default();
        root.insert("format".into(), 1.into());
        let entries = root
            .entry("entries")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or_else(unreadable)?;
        let entry = entries
            .entry(KEY)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or_else(unreadable)?;
        if entry
            .get("version")
            .is_some_and(|version| version.as_u64() != Some(VERSION))
        {
            return Err(unreadable());
        }
        let revision = entry.get("revision").and_then(Value::as_u64).unwrap_or(0);
        let mut value = entry
            .get("value")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        options.merge(&mut value);
        let value = Value::Object(value);
        if value.to_string().len() > VALUE_LIMIT {
            return Err("The logo and favicon are too large to keep.".into());
        }
        entry.insert("version".into(), VERSION.into());
        entry.insert("revision".into(), (revision + 1).into());
        entry.insert("value".into(), value);
        let text = Value::Object(root).to_string();
        if text.len() as u64 > FILE_LIMIT {
            return Err("This addon storage scope is full.".into());
        }
        let write = || -> io::Result<()> {
            if let Some(parent) = self.file.parent() {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)?;
            }
            hibi_workspace::write_atomic(&self.file, &text)?;
            fs::set_permissions(&self.file, fs::Permissions::from_mode(0o600))
        };
        write().map_err(|err| err.to_string())
    }
}

/// Electron's `storedValue`: a saved copy missing one of the first keys it wrote is not trusted.
fn stored(value: &Value, name: &str, theme: &Theme) -> Option<ExportOptions> {
    let object = value.as_object()?;
    let strings = [
        "title",
        "description",
        "author",
        "language",
        "url",
        "socialImage",
        "logo",
        "favicon",
        "css",
    ];
    let flags = [
        "singleFile",
        "autoSeo",
        "indexing",
        "graph",
        "lockTheme",
        "passwordProtected",
    ];
    if !strings
        .iter()
        .all(|key| object.get(*key).is_some_and(Value::is_string))
        || !flags
            .iter()
            .all(|key| object.get(*key).is_some_and(Value::is_boolean))
    {
        return None;
    }
    let saved = object.get("theme").filter(|theme| theme.is_object())?;
    let options = ExportOptions::new(value, name, theme).validate().ok()?;
    (saved["mode"] == options.theme.mode.id()
        && saved["light"] == options.theme.light.as_str()
        && saved["dark"] == options.theme.dark.as_str())
    .then_some(options)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defaults() -> ExportOptions {
        ExportOptions::new(&Value::Null, "Notes", &Theme::default())
    }

    #[test]
    fn defaults_and_checks_match_electron() {
        let options = defaults();
        assert!(options.single_file && options.auto_seo && options.indexing && options.graph);
        assert!(options.outline && options.pagination);
        assert!(!options.lock_theme && !options.password_protected && !options.wide);
        assert_eq!(
            (options.title.as_str(), options.language.as_str()),
            ("Notes", "en")
        );
        let checked = |edit: fn(&mut ExportOptions)| {
            let mut options = defaults();
            edit(&mut options);
            options.validate()
        };
        assert_eq!(
            checked(|o| {
                o.single_file = false;
                o.url = " HTTPS://Example.COM:443/docs?q=1#top ".into();
            })
            .unwrap()
            .url,
            "https://example.com/docs/"
        );
        assert_eq!(
            checked(|o| o.url = "http://example.com".into())
                .unwrap()
                .url,
            "http://example.com/"
        );
        for url in [
            "javascript:alert(1)",
            "example.com",
            "ftp://example.com/",
            "https://me:secret@example.com/",
            "https://exa mple.com/",
            "https://",
        ] {
            let mut options = defaults();
            options.url = url.into();
            assert!(options.validate().is_err(), "{url}");
        }
        assert!(checked(|o| o.social_image = "javascript://x".into()).is_err());
        assert!(checked(|o| o.language = "english".into()).is_err());
        assert!(checked(|o| o.language = "zh-Hant-TW".into()).is_ok());
        assert!(checked(|o| o.logo = "https://example.com/a.png".into()).is_err());
        assert!(checked(|o| o.logo = "data:image/png;base64,aGk=".into()).is_ok());
        assert!(checked(|o| o.title = "a".repeat(501)).is_err());
        assert!(checked(|o| o.css = "a".repeat(CSS_LIMIT + 1)).is_err());
    }

    #[test]
    fn electrons_stored_options_are_read_and_unknown_keys_survive() {
        let support = tempfile::tempdir().unwrap();
        let store = Store::locate(support.path(), Path::new("/tmp/garden")).unwrap();
        // The id is Electron's: the SHA-256 of the workspace path.
        assert!(store.file.ends_with(format!(
            "hibi/addon-storage/workspace/{}/documentation.json",
            hex(&Sha256::digest(b"/tmp/garden"))
        )));
        let loaded = store.load("Garden", &Theme::default());
        assert!(loaded.warning.is_none() && !loaded.saved);

        fs::create_dir_all(store.file.parent().unwrap()).unwrap();
        let value = json!({
            "singleFile": false, "title": "Theirs", "description": "", "author": "", "language": "fr",
            "url": "https://example.com/", "socialImage": "", "logo": "", "favicon": "", "css": "",
            "autoSeo": true, "indexing": false, "graph": true, "lockTheme": true,
            "passwordProtected": false, "future": {"deep": [1, 2]},
            "theme": {"mode": "dark", "light": "hibi-light", "dark": "someones.theme", "extra": 1},
        });
        let file = json!({"format": 1, "kept": true, "entries": {
            "export-options": {"version": 1, "revision": 4, "value": value, "note": "x"},
            "other": {"version": 2, "revision": 1, "value": 3},
        }});
        fs::write(&store.file, file.to_string()).unwrap();
        let loaded = store.load("Garden", &Theme::default());
        assert!(loaded.warning.is_none() && loaded.saved);
        assert_eq!(loaded.options.title, "Theirs");
        assert_eq!(loaded.options.theme.dark, "someones.theme");
        assert!(!loaded.options.single_file && loaded.options.lock_theme);

        let mut options = loaded.options;
        options.title = "Ours".into();
        store.save(&options).unwrap();
        let saved: Value = serde_json::from_str(&fs::read_to_string(&store.file).unwrap()).unwrap();
        let entry = &saved["entries"]["export-options"];
        assert_eq!(saved["kept"], true);
        assert_eq!(saved["entries"]["other"]["value"], 3);
        assert_eq!(
            (&entry["revision"], &entry["note"]),
            (&json!(5), &json!("x"))
        );
        assert_eq!(entry["value"]["title"], "Ours");
        assert_eq!(entry["value"]["future"]["deep"][1], 2);
        assert_eq!(entry["value"]["theme"]["extra"], 1);
        assert_eq!(entry["value"]["theme"]["dark"], "someones.theme");
        assert_eq!(
            fs::metadata(&store.file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn unreadable_copies_give_defaults_and_stay_as_they_were() {
        let support = tempfile::tempdir().unwrap();
        let store = Store::locate(support.path(), Path::new("/tmp/garden")).unwrap();
        fs::create_dir_all(store.file.parent().unwrap()).unwrap();
        for (text, warning) in [
            ("{not json", "unavailable"),
            (r#"{"format":2,"entries":{}}"#, "unavailable"),
            (
                r#"{"format":1,"entries":{"export-options":{"version":2,"revision":1,"value":{}}}}"#,
                "different version",
            ),
            (
                r#"{"format":1,"entries":{"export-options":{"version":1,"revision":1,"value":{}}}}"#,
                "could not be read",
            ),
        ] {
            fs::write(&store.file, text).unwrap();
            let loaded = store.load("Garden", &Theme::default());
            assert!(loaded.warning.unwrap().contains(warning), "{text}");
            assert_eq!(loaded.options.title, "Garden");
            if warning != "could not be read" {
                assert!(store.save(&loaded.options).is_err());
            }
            assert_eq!(fs::read_to_string(&store.file).unwrap(), text);
        }
    }

    #[test]
    fn the_app_that_saved_last_is_shared_with() {
        let support = tempfile::tempdir().unwrap();
        fs::create_dir(support.path().join("hibi-dev")).unwrap();
        let store = Store::locate(support.path(), Path::new("/tmp/garden")).unwrap();
        assert!(store.file.starts_with(support.path().join("hibi-dev")));
        assert_eq!(store.graph_enabled(), None);
        fs::write(
            support.path().join("hibi-dev/addons.json"),
            r#"{"graph":true}"#,
        )
        .unwrap();
        assert_eq!(store.graph_enabled(), Some(true));
    }
}

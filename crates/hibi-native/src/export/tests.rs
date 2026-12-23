//! The exporter's own output, and the dialog driven through `Runtime` as a person would.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::Duration;

use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

use super::options::{ExportOptions, Theme};
use super::site::Workspace;
use super::*;
use crate::{State, app};

const DT: f64 = 1.0 / 60.0;
const PASSWORD: &str = "correct horse battery";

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
            display_math: DisplayMath::Latex,
        },
    )
    .unwrap();
    assert!(body.contains("alt=\"x^2\""));
    assert!(body.contains("<div class=\"math-block\">"));
    assert!(body.matches("data:image/svg+xml;base64,").count() >= 2);
}

fn options(title: &str) -> ExportOptions {
    ExportOptions::new(&serde_json::Value::Null, title, &Theme::default())
}

#[test]
fn workspace_export_uses_drafts_embeds_images_and_rewrites_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("notes")).unwrap();
    std::fs::write(root.join("README.md"), "Saved").unwrap();
    std::fs::write(root.join("notes/Two.md"), "## Second").unwrap();
    std::fs::write(root.join("sample.png"), b"image fixture").unwrap();
    let workspace = Workspace {
        root,
        title: "Workspace & notes".into(),
        files: vec!["notes/Two.md".into(), "README.md".into()],
        drafts: HashMap::from([(
            "README.md".into(),
            "---\nsecret: omitted\n---\n# Unsaved\n\n[[Two]] and ![Photo](sample.png)\n\n<script>raw</script>\n\n[bad](javascript:bad())".into(),
        )]),
        pandoc: None,
        display_math: DisplayMath::Latex,
    };
    let site = workspace
        .build(options("Workspace & notes"), false)
        .unwrap();
    let result = site.single("").unwrap();
    assert!(result.contains("<h1 data-anchor=\"unsaved\">Unsaved</h1>"));
    assert!(result.contains("<a href=\"#page=notes%2FTwo.md\">Two</a>"));
    assert!(result.contains("data:image/png;base64,aW1hZ2UgZml4dHVyZQ=="));
    assert!(result.contains("<title>Unsaved · Workspace &amp; notes</title>"));
    assert!(!result.contains("secret") && !result.contains("<script>raw"));
    assert!(!result.contains("javascript:bad"));
}

#[test]
fn static_site_uses_separate_pages_and_relative_links_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("notes")).unwrap();
    std::fs::write(root.join("README.md"), "# Home\n\n[[Other & café.md]]").unwrap();
    std::fs::write(
        root.join("notes/Other & café.md"),
        "# Other\n\n## Deep part\n\n[[README]] [top](../README.md) [here](#deep-part) [[README#Home]]",
    )
    .unwrap();
    // A folder that already has the name stays as it is.
    std::fs::create_dir(root.join("Garden-site")).unwrap();
    std::fs::write(root.join("Garden-site/keep.txt"), "mine").unwrap();
    let render = || {
        let mut options = options("Garden");
        options.single_file = false;
        Workspace {
            root: root.clone(),
            title: "Garden".into(),
            files: vec!["notes/Other & café.md".into(), "README.md".into()],
            drafts: HashMap::new(),
            pandoc: None,
            display_math: DisplayMath::Latex,
        }
        .build(options, false)
        .unwrap()
        .write_folder(&root, "")
        .unwrap()
    };
    let export = render();
    assert_eq!(export, root.join("Garden-site-2"));
    assert_eq!(
        std::fs::read_to_string(root.join("Garden-site/keep.txt")).unwrap(),
        "mine"
    );
    let read = |path: &str| std::fs::read_to_string(export.join(path)).unwrap();
    let home = read("index.html");
    let other = read("notes/Other & café.md/index.html");
    assert!(
        home.contains("<a href=\"./notes/Other%20%26%20caf%C3%A9.md/\">Other &amp; café.md</a>")
    );
    assert!(other.contains("<a href=\"../../\">README</a>"));
    assert!(other.contains("<a href=\"../../\">top</a>"));
    assert!(other.contains("<a href=\"../../#home\">README#Home</a>"));
    assert!(other.contains("<a href=\"#deep-part\">here</a>"));
    assert!(other.contains("<h2 id=\"deep-part\">Deep part</h2>"));
    assert!(other.contains("href=\"../../hibi-assets/site.css\""));
    assert!(export.join("hibi-assets/site.css").exists());
    assert!(export.join("README.md/index.html").exists());
    // No site URL: nothing to be canonical about, and no sitemap.
    assert!(!home.contains("rel=\"canonical\"") && !export.join("sitemap.xml").exists());
    assert_eq!(read("robots.txt"), "User-agent: *\nAllow: /\n");
    assert_ne!(export, render());
}

#[test]
fn a_large_folder_keeps_one_copy_of_its_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let files: Vec<String> = (0..300).map(|i| format!("Note number {i:03}.md")).collect();
    for file in &files {
        std::fs::write(root.join(file), "Text").unwrap();
    }
    let mut options = options("Many");
    options.single_file = false;
    let output = Workspace {
        root,
        title: "Many".into(),
        files,
        drafts: HashMap::new(),
        pandoc: None,
        display_math: DisplayMath::Latex,
    }
    .build(options, false)
    .unwrap()
    .folder("")
    .unwrap();
    let file = |name: &str| &output.iter().find(|(path, _)| path == name).unwrap().1;
    assert!(file("hibi-assets/nav.js").contains("Note%20number%20299.md/"));
    assert!(file("index.html").contains("data-nav=\"Note number 299.md\""));
    let other = file("Note number 007.md/index.html");
    assert!(!other.contains("data-nav="));
    assert!(other.contains("<script src=\"../hibi-assets/nav.js\" defer></script>"));
    assert!(other.contains("class=\"site-pagination\""));
    assert!(other.len() < 8 * 1024, "{}", other.len());
}

/// A workspace in a temporary folder, with a folder standing in for Application Support.
struct Garden {
    dir: tempfile::TempDir,
}

impl Garden {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let garden = Self { dir };
        garden.file(
            "Plants/README.md",
            "---\ntitle: Zinnia register\ndescription: Marigold ledger\n---\n\n## Quillwort\n\nPeriwinkle paragraph with [[Sorrel]] and ![Bloom](bloom.png) and [bad](javascript:alert(1)).\n",
        );
        garden.file("Plants/bloom.png", "Snapdragon bytes");
        garden.file(
            "Sorrel.md",
            "# Tarragon\n\nChicory <img src=x onerror=alert(1)> text.\n",
        );
        garden.file(
            "README.md",
            "# Foxglove\n\nHellebore intro.\n\n[[Sorrel]]\n",
        );
        garden.file(".hidden.md", "# Nightshade\n");
        std::fs::create_dir(garden.path().join("support")).unwrap();
        std::fs::create_dir(garden.path().join("out")).unwrap();
        garden
    }

    fn path(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn root(&self) -> PathBuf {
        self.path().join("Verbena")
    }

    fn file(&self, rel: &str, text: &str) {
        let path = self.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn open(&self, height: f32) -> Runtime<State> {
        let mut state = State::load(None).unwrap();
        state.ui.prefs.autosave.enabled = false;
        state.export.support = Some(self.path().join("support"));
        state.open_workspace(&self.root()).unwrap();
        let mut rt = app(state).headless_runtime((1050.0, height), Env::new(true, 2.0));
        rt.frame(0.0);
        rt
    }

    fn saved(&self) -> serde_json::Value {
        let store = options::Store::locate(&self.path().join("support"), &self.root()).unwrap();
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(store.file).unwrap())
            .unwrap()["entries"]["export-options"]["value"]
            .clone()
    }
}

fn settle(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(DT);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD,
    });
    settle(rt);
}

/// Runs a command from the palette.
fn run(rt: &mut Runtime<State>, command_name: &str) {
    command(rt, 'k');
    type_text(rt, command_name);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    settle(rt);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    settle(rt);
    assert!(rt.find(key).is_some(), "no element {key}");
    rt.click(key);
    settle(rt);
}

/// Types into a password field, which takes keys rather than composed text.
fn secret(rt: &mut Runtime<State>, key: &str, text: &str) {
    click(rt, key);
    command(rt, 'a');
    for c in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(c.to_string()),
            mods: Mods::NONE,
        });
    }
    settle(rt);
}

fn fill(rt: &mut Runtime<State>, key: &str, text: &str) {
    click(rt, key);
    command(rt, 'a');
    type_text(rt, text);
}

fn choose(rt: &mut Runtime<State>, select: &str, id: &str) {
    click(rt, &format!("{select}-trigger"));
    click(rt, &format!("{select}-option-{id}"));
}

fn form(rt: &Runtime<State>) -> &dialog::Form {
    rt.state.export.dialog.as_deref().expect("dialog is open")
}

/// Waits for the worker: PBKDF2 alone takes a while in a test build.
fn finish(rt: &mut Runtime<State>) {
    for _ in 0..1200 {
        if rt
            .state
            .export
            .dialog
            .as_ref()
            .is_none_or(|form| !form.busy)
        {
            settle(rt);
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
        rt.frame(DT);
    }
    panic!("the export did not finish");
}

fn export_to(rt: &mut Runtime<State>, path: PathBuf) {
    click(rt, "export-run");
    assert!(rt.file_dialog().is_some(), "{:?}", form(rt).error);
    rt.resolve_file_dialog(Some(path)).unwrap();
    rt.frame(DT);
    finish(rt);
}

fn files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

#[test]
fn the_dialog_writes_a_static_site_and_keeps_its_options_for_electron() {
    let garden = Garden::new();
    let mut rt = garden.open(1600.0);
    // An edit that isn't saved goes into the site.
    rt.state
        .open_file(&garden.root().join("README.md"))
        .unwrap();
    let note = rt.state.active_note().unwrap();
    rt.state.notes[note]
        .edit
        .replace_text("# Foxglove\n\nHellebore intro, unsaved.\n\n[[Sorrel]]\n");

    run(&mut rt, "Export workspace to HTML");
    let shown = form(&rt);
    assert!(shown.warning.is_none() && shown.error.is_none());
    // Electron's defaults: one file, the workspace's name, no password.
    assert!(rt.find("export-singleFile").is_some());
    assert!(rt.find("export-experimental").is_none());
    assert!(rt.find("export-password").is_none());

    fill(&mut rt, "export-title", "Lupin <Lab> & \"Co\"");
    fill(&mut rt, "export-description", "All about lupins");
    click(&mut rt, "export-singleFile");
    assert!(rt.find("export-experimental").is_some());
    choose(&mut rt, "export-mode", "light");
    choose(&mut rt, "export-light", "vscode-light");
    click(&mut rt, "export-section-layout");
    choose(&mut rt, "export-homePage", "Sorrel.md");
    choose(&mut rt, "export-contentWidth", "wide");
    fill(&mut rt, "export-footer", "© <b>Lupin</b>");
    click(&mut rt, "export-section-search");
    fill(&mut rt, "export-url", "javascript:alert(1)");
    click(&mut rt, "export-run");
    assert!(
        rt.file_dialog().is_none(),
        "a bad URL stops before the picker"
    );
    assert!(
        form(&rt)
            .error
            .as_deref()
            .unwrap()
            .contains("HTTP or HTTPS")
    );
    assert!(rt.find("export-error").is_some());
    fill(&mut rt, "export-url", "https://example.com/docs");
    fill(&mut rt, "export-author", "A. Grower");
    click(&mut rt, "export-section-css");
    fill(
        &mut rt,
        "export-css",
        ".site-footer { letter-spacing: 1px }",
    );

    // Cancelling the picker keeps the dialog and its choices.
    click(&mut rt, "export-run");
    assert_eq!(
        rt.file_dialog().map(|(kind, _)| kind),
        Some(rune::FileDialogKind::Folder)
    );
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert_eq!(form(&rt).error, None);

    export_to(&mut rt, garden.path().join("out"));
    assert!(rt.state.export.dialog.is_none(), "it closes when done");
    assert_eq!(rt.state.error, None);
    let out = garden.path().join("out/Verbena-site");
    let read = |path: &str| std::fs::read_to_string(out.join(path)).unwrap();
    let written: Vec<String> = files(&out)
        .iter()
        .map(|path| path.strip_prefix(&out).unwrap().display().to_string())
        .collect();
    assert_eq!(
        written,
        [
            "Plants/README.md/index.html",
            "README.md/index.html",
            "Sorrel.md/index.html",
            "hibi-assets/custom.css",
            "hibi-assets/data.js",
            "hibi-assets/site.css",
            "hibi-assets/site.js",
            "index.html",
            "robots.txt",
            "sitemap.xml",
        ]
    );
    let home = read("index.html");
    let title = "Tarragon · Lupin &lt;Lab&gt; &amp; &quot;Co&quot;";
    assert!(
        home.contains(&format!("<title>{title}</title>")),
        "Sorrel is home"
    );
    assert!(home.contains("<link rel=\"canonical\" href=\"https://example.com/docs/\">"));
    assert!(home.contains("<meta property=\"og:url\" content=\"https://example.com/docs/\">"));
    assert!(home.contains("<meta name=\"author\" content=\"A. Grower\">"));
    assert!(home.contains("<meta name=\"robots\" content=\"index, follow\">"));
    assert!(home.contains("\"@type\":\"WebPage\""));
    assert!(home.contains("data-width=\"wide\""));
    assert!(home.contains("© &lt;b&gt;Lupin&lt;/b&gt;</footer>"));
    // The note's HTML stays text.
    assert!(home.contains("&lt;img src=x onerror=alert(1)&gt;") && !home.contains("<img src=x"));
    let plants = read("Plants/README.md/index.html");
    assert!(
        plants.contains("<title>Zinnia register · Lupin"),
        "the property titles it"
    );
    assert!(plants.contains("<meta name=\"description\" content=\"Marigold ledger\">"));
    assert!(
        plants.contains(
            "<link rel=\"canonical\" href=\"https://example.com/docs/Plants/README.md/\">"
        )
    );
    assert!(plants.contains("class=\"site-outline\""));
    assert!(!plants.contains("javascript:"));
    assert!(read("README.md/index.html").contains("Hellebore intro, unsaved."));
    assert_eq!(
        read("sitemap.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\"><url><loc>https://example.com/docs/</loc></url><url><loc>https://example.com/docs/Plants/README.md/</loc></url><url><loc>https://example.com/docs/README.md/</loc></url></urlset>"
    );
    assert_eq!(
        read("robots.txt"),
        "User-agent: *\nAllow: /\nSitemap: https://example.com/docs/sitemap.xml\n"
    );
    let css = read("hibi-assets/custom.css");
    assert!(css.contains("@layer hibi-theme {:root{color-scheme:light;"));
    assert!(css.ends_with(".site-footer { letter-spacing: 1px }"));
    assert!(css.contains("Copyright (c) 2015 - present Microsoft Corporation"));
    let data = read("hibi-assets/data.js");
    assert!(data.contains("Periwinkle") && data.contains("quillwort"));
    // Hidden files stay out, as in Electron.
    assert!(files(&out).iter().all(|path| {
        !std::fs::read_to_string(path)
            .unwrap()
            .contains("Nightshade")
    }));
    // The note on disk was never saved by exporting.
    assert!(
        !std::fs::read_to_string(garden.root().join("README.md"))
            .unwrap()
            .contains("unsaved")
    );

    let value = garden.saved();
    assert_eq!(value["title"], "Lupin <Lab> & \"Co\"");
    assert_eq!(value["url"], "https://example.com/docs/");
    assert_eq!(value["singleFile"], false);
    assert_eq!(value["homePage"], "Sorrel.md");
    assert_eq!(value["contentWidth"], "wide");
    assert_eq!(value["theme"]["mode"], "light");
    assert_eq!(value["theme"]["light"], "vscode-light");
    assert_eq!(value["passwordProtected"], false);
    // Without Electron's addons to go by, what the dialog showed is what is kept.
    assert_eq!(value["graph"], false);

    // Reopening shows what was saved.
    run(&mut rt, "Export workspace to HTML");
    let shown = form(&rt);
    assert!(shown.warning.is_none());
    assert!(rt.find("export-experimental").is_some());
    click(&mut rt, "export-section-layout");
    let text = |rt: &Runtime<State>, key: &str| {
        rt.elements()
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.contains(key)))
            .filter_map(|e| e.text.clone())
            .collect::<BTreeSet<String>>()
    };
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Sorrel.md")),
        "{:?}",
        text(&rt, "export-homePage")
    );
    // Escape leaves without exporting.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert!(rt.state.export.dialog.is_none());
}

/// Everything that must not be readable in a protected export.
fn secrets() -> Vec<String> {
    let mut secrets: Vec<String> = [
        "Verbena",
        "Plants",
        "Sorrel",
        "bloom",
        "Zinnia",
        "Marigold",
        "Quillwort",
        "quillwort",
        "Periwinkle",
        "Snapdragon",
        "Foxglove",
        "Hellebore",
        "Tarragon",
        "Chicory",
        "Lupin",
        "Delphinium",
        "example.com",
        "A. Grower",
        "letter-spacing: 3px",
        "vscode",
        PASSWORD,
    ]
    .map(str::to_owned)
    .into();
    // The picture, as it is and as a data URL carries it.
    secrets.push(STANDARD.encode("Snapdragon bytes"));
    secrets
}

fn unlock(target: &Path, password: &str) -> Option<serde_json::Value> {
    let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/export/unlock-harness.cjs");
    let output = match Command::new("node")
        .arg(harness)
        .arg(target)
        .arg(password)
        .output()
    {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("node isn’t installed: the exported page’s script was not run");
            return None;
        }
        Err(err) => panic!("{err}"),
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(serde_json::from_slice(&output.stdout).unwrap())
}

#[test]
fn a_protected_export_shows_nothing_until_its_own_script_opens_it() {
    let garden = Garden::new();
    let support = garden.path().join("support/hibi");
    std::fs::create_dir_all(&support).unwrap();
    std::fs::write(support.join("addons.json"), r#"{"graph":true}"#).unwrap();
    let mut rt = garden.open(1600.0);
    run(&mut rt, "Export workspace to HTML");
    fill(&mut rt, "export-title", "Delphinium");
    fill(&mut rt, "export-description", "Marigold summary");
    click(&mut rt, "export-section-layout");
    fill(&mut rt, "export-footer", "Lupin footer");
    click(&mut rt, "export-section-search");
    fill(&mut rt, "export-url", "https://example.com/");
    fill(&mut rt, "export-author", "A. Grower");
    click(&mut rt, "export-section-css");
    fill(&mut rt, "export-css", "h1 { letter-spacing: 3px }");
    choose(&mut rt, "export-dark", "vscode-dark");
    click(&mut rt, "export-section-password");
    click(&mut rt, "export-protect");
    assert!(rt.find("export-protected").is_some());
    secret(&mut rt, "export-password", "short");
    click(&mut rt, "export-run");
    assert!(rt.file_dialog().is_none());
    assert_eq!(
        form(&rt).error.as_deref(),
        Some("Use a password of at least 8 characters.")
    );
    secret(&mut rt, "export-password", PASSWORD);
    // The field hides what was typed.
    assert!(
        rt.elements()
            .iter()
            .all(|e| e.text.as_deref().is_none_or(|t| !t.contains(PASSWORD)))
    );
    let single = garden.path().join("out/site.html");
    export_to(&mut rt, single.clone());
    assert_eq!(rt.state.error, None);

    let value = garden.saved();
    assert_eq!(value["passwordProtected"], true);
    assert_eq!(value["indexing"], true, "the choice is kept for later");
    for path in files(&garden.path().join("support")) {
        assert!(
            !std::fs::read_to_string(path).unwrap().contains(PASSWORD),
            "the password was stored"
        );
    }

    // The same again as a folder.
    run(&mut rt, "Export workspace to HTML");
    assert!(rt.find("export-password").is_some(), "protection stays on");
    assert_eq!(form_password(&rt), "", "but the password was not kept");
    click(&mut rt, "export-singleFile");
    secret(&mut rt, "export-password", PASSWORD);
    export_to(&mut rt, garden.path().join("out"));
    assert_eq!(rt.state.error, None);
    let folder = garden.path().join("out/Verbena-site");
    let names: Vec<String> = files(&folder)
        .iter()
        .map(|path| path.strip_prefix(&folder).unwrap().display().to_string())
        .collect();
    assert_eq!(
        names,
        [
            "hibi-assets/site.css",
            "hibi-assets/site.js",
            "hibi-assets/workspace.js",
            "index.html",
            "robots.txt",
        ]
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("robots.txt")).unwrap(),
        "User-agent: *\nDisallow: /\n"
    );

    // Neither the files nor their names hold anything of the workspace. The fonts and the
    // ciphertext are random-looking text, so look for words and whole encodings only.
    for path in files(&folder).iter().chain([&single]) {
        let text = std::fs::read_to_string(path).unwrap();
        let name = path.strip_prefix(garden.path().join("out")).unwrap();
        let name = name.strip_prefix("Verbena-site").unwrap_or(name);
        for secret in secrets() {
            assert!(!text.contains(&secret), "{secret:?} in {}", name.display());
            assert!(!name.display().to_string().contains(&secret));
        }
        if name.extension().is_some_and(|e| e == "html") {
            assert!(text.contains("<title>Protected site</title>"));
            assert!(text.contains("<meta name=\"robots\" content=\"noindex, nofollow\">"));
            assert!(!text.contains("rel=\"canonical\"") && !text.contains("name=\"description\""));
        }
    }

    for target in [&single, &folder] {
        let Some(wrong) = unlock(target, "wrong horse battery") else {
            return;
        };
        assert_eq!(wrong["error"], "Incorrect password or damaged export.");
        assert_eq!(wrong["html"], "");
        let opened = unlock(target, PASSWORD).unwrap();
        assert_eq!(opened["error"], "");
        assert_eq!(opened["title"], "Foxglove · Delphinium");
        let html = opened["html"].as_str().unwrap();
        for shown in ["Periwinkle", "Hellebore", "Lupin footer", "Zinnia register"] {
            assert!(html.contains(shown), "{shown}");
        }
        assert!(html.contains(&STANDARD.encode("Snapdragon bytes")));
        assert!(html.contains("#page=Sorrel.md"));
        assert!(
            !html.contains("site-theme"),
            "no picker on a protected site"
        );
        assert!(
            opened["css"]
                .as_str()
                .unwrap()
                .contains("letter-spacing: 3px")
        );
    }
}

fn form_password(rt: &Runtime<State>) -> &str {
    form(rt).password()
}

#[test]
fn the_graph_links_notes_and_the_picker_follows_lock_theme() {
    let garden = Garden::new();
    let mut rt = garden.open(1600.0);
    run(&mut rt, "Export workspace to HTML");
    // Without Electron's Graph addon the graph starts off.
    let single = garden.path().join("out/plain.html");
    export_to(&mut rt, single.clone());
    let plain = std::fs::read_to_string(&single).unwrap();
    assert!(!plain.contains("aria-label=\"Open graph\""));
    assert!(plain.contains("aria-label=\"Color scheme\""));
    assert!(plain.contains(":root[data-scheme=\"nord\"]"));

    run(&mut rt, "Export workspace to HTML");
    click(&mut rt, "export-graph");
    click(&mut rt, "export-lockTheme");
    let single = garden.path().join("out/graph.html");
    export_to(&mut rt, single.clone());
    let graph = std::fs::read_to_string(&single).unwrap();
    assert!(graph.contains("aria-label=\"Open graph\""));
    assert!(!graph.contains("aria-label=\"Color scheme\""));
    assert!(!graph.contains(":root[data-scheme=\"nord\"]"));
    // Plants/README.md and README.md both link to Sorrel.md, which is page 2.
    assert!(graph.contains("\"edges\":[[0,2],[1,2]]"));
    assert_eq!(garden.saved()["graph"], true);
    assert_eq!(garden.saved()["lockTheme"], true);
}

#[test]
fn a_copy_the_other_app_wrote_badly_is_left_alone_and_the_export_still_happens() {
    let garden = Garden::new();
    let store = options::Store::locate(&garden.path().join("support"), &garden.root()).unwrap();
    std::fs::create_dir_all(store.file.parent().unwrap()).unwrap();
    std::fs::write(&store.file, "{broken").unwrap();
    let mut rt = garden.open(1600.0);
    run(&mut rt, "Export workspace to HTML");
    assert!(form(&rt).warning.unwrap().contains("will not be changed"));
    assert!(rt.find("export-warning").is_some());
    export_to(&mut rt, garden.path().join("out/site.html"));
    assert!(garden.path().join("out/site.html").exists());
    assert!(
        rt.state
            .error
            .as_deref()
            .unwrap()
            .contains("Export options were not saved.")
    );
    assert_eq!(std::fs::read_to_string(&store.file).unwrap(), "{broken");

    // A home page that has gone is named, and refused.
    let value = serde_json::json!({
        "singleFile": true, "title": "T", "description": "", "author": "", "language": "en",
        "url": "", "socialImage": "", "logo": "", "favicon": "", "css": "", "autoSeo": true,
        "indexing": true, "graph": true, "lockTheme": false, "passwordProtected": false,
        "homePage": "Gone.md",
        "theme": {"mode": "system", "light": "hibi-light", "dark": "hibi-dark"},
    });
    let file = serde_json::json!({"format": 1, "entries": {
        "export-options": {"version": 1, "revision": 1, "value": value},
    }});
    std::fs::write(&store.file, file.to_string()).unwrap();
    run(&mut rt, "Export workspace to HTML");
    click(&mut rt, "export-run");
    rt.resolve_file_dialog(Some(garden.path().join("out/gone.html")))
        .unwrap();
    rt.frame(DT);
    finish(&mut rt);
    assert_eq!(
        form(&rt).error.as_deref(),
        Some("Choose a home page that exists in this workspace.")
    );
    assert!(!garden.path().join("out/gone.html").exists());
}

#[test]
fn the_static_folder_command_opens_the_dialog_set_to_a_folder() {
    let garden = Garden::new();
    let mut rt = garden.open(720.0);
    run(&mut rt, "Export workspace to static folder");
    assert!(rt.find("export-experimental").is_some());
    assert!(rt.state.modal());
    // Shortcuts underneath the dialog do nothing.
    let tabs = rt.state.tabs.len();
    command(&mut rt, 'n');
    assert_eq!(rt.state.tabs.len(), tabs);
}

#[test]
fn several_notes_make_one_page_and_typeset_files_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (name, text) in [
        ("One.md", "# One\n"),
        ("Two.txt", "plain <two>"),
        ("Three.typ", "= 3"),
    ] {
        std::fs::write(root.join(name), text).unwrap();
    }
    let mut state = State::load(None).unwrap().with_prefs(None);
    state.open_workspace(&root).unwrap();
    state.open_file(&root.join("One.md")).unwrap();
    let note = state.active_note().unwrap();
    state.notes[note].edit.amend_text("# One, not saved\n");

    let chosen = state.chosen_entries(&["One.md".into(), "Two.txt".into(), "Three.typ".into()]);
    let (bodies, left_out) = combined(&state, chosen);
    assert_eq!(left_out, ["Three.typ"]);
    let page = join(&MarkdownHtml::new().unwrap(), bodies).unwrap();
    let (one, two) = page.split_once("<div class=\"page-break\"></div>").unwrap();
    assert!(one.contains("One, not saved"), "{one}");
    assert!(two.contains("plain &lt;two&gt;"), "{two}");
}

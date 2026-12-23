//! The "Export workspace" dialog (`ExportDialog.tsx`): the site's options, in Electron's order
//! and wording. Site addons are left out, as native Hibi has none to include.

use std::collections::HashSet;
use std::io::Read;

use hibi_theme::{Appearance, Mode, metrics, type_scale};
use rune::{El, TextEdit, TextStyle, Tx, col, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, Select, SelectAppearance, SelectOption, SelectState,
    Switch, TextArea, TextInput,
};

use super::options::{ExportOptions, Store, Theme, length};
use super::site::Workspace;
use super::*;
use crate::{SANS, UI, icons};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Branding,
    Layout,
    Search,
    Password,
    Css,
}

/// The open dialog: a working copy of the options. Text lives in the fields until export.
pub struct Form {
    root: PathBuf,
    store: Option<Store>,
    options: ExportOptions,
    pub warning: Option<&'static str>,
    pub error: Option<String>,
    pub busy: bool,
    pages: Vec<String>,
    open: HashSet<Section>,
    title: TextEdit,
    description: TextEdit,
    author: TextEdit,
    language: TextEdit,
    url: TextEdit,
    social_image: TextEdit,
    footer: TextEdit,
    password: TextEdit,
    css: TextEdit,
    home: SelectState,
    width: SelectState,
    mode: SelectState,
    light: SelectState,
    dark: SelectState,
    /// The stored `graph`, written back unless the toggle was used. Without it, the choice
    /// shown is what gets saved.
    kept_graph: Option<bool>,
}

/// Opens the dialog with the workspace's saved options. `single` overrides the saved choice
/// between one file and a folder, for the command that names the folder.
pub fn open(s: &mut State, single: Option<bool>) {
    if s.export.pending() || s.export.dialog.is_some() {
        return;
    }
    let Some(workspace) = Workspace::snapshot(s) else {
        return;
    };
    let root = workspace.root.clone();
    let prefs = &s.ui.prefs;
    let theme = Theme {
        mode: prefs.mode,
        light: prefs.light.clone(),
        dark: prefs.dark.clone(),
    };
    let store = s
        .export
        .support
        .as_deref()
        .and_then(|support| Store::locate(support, &root));
    let (mut options, warning, saved) = match &store {
        Some(store) => {
            let loaded = store.load(&workspace.title, &theme);
            (loaded.options, loaded.warning, loaded.saved)
        }
        None => (
            ExportOptions::new(&serde_json::Value::Null, &workspace.title, &theme),
            None,
            false,
        ),
    };
    let stored_graph = options.graph;
    // As Electron: a graph only where Graph is on. Without Electron, off until asked for.
    let graph_addon = store.as_ref().and_then(Store::graph_enabled);
    options.graph = match graph_addon {
        Some(enabled) => enabled && stored_graph,
        None => saved && stored_graph,
    };
    if let Some(single) = single {
        options.single_file = single;
    }
    let edit = |text: &str| TextEdit::new(text);
    let mut open = HashSet::from([Section::Branding]);
    if options.password_protected {
        open.insert(Section::Password);
    }
    s.export.dialog = Some(Box::new(Form {
        title: edit(&options.title),
        description: edit(&options.description),
        author: edit(&options.author),
        language: edit(&options.language),
        url: edit(&options.url),
        social_image: edit(&options.social_image),
        footer: edit(&options.footer),
        password: TextEdit::new("").secure(),
        css: edit(&options.css),
        root,
        store,
        options,
        warning,
        error: None,
        busy: false,
        pages: workspace.files,
        open,
        home: SelectState::new(),
        width: SelectState::new(),
        mode: SelectState::new(),
        light: SelectState::new(),
        dark: SelectState::new(),
        kept_graph: graph_addon.map(|_| stored_graph),
    }));
}

/// The dialog over the sample workspace, for captures.
pub fn scene(s: &mut State, protected: bool) {
    s.workspace_scene(false);
    open(s, protected.then_some(false));
    let Some(dialog) = &mut s.export.dialog else {
        return;
    };
    if protected {
        dialog.options.password_protected = true;
        dialog.password.replace_text("correct horse");
        dialog.open = HashSet::from([Section::Password]);
    }
}

pub fn close(s: &mut State, tx: &mut Tx) {
    if s.export.dialog.as_ref().is_some_and(|form| !form.busy) {
        s.export.dialog = None;
        s.focus_active(tx);
    }
}

fn form(s: &mut State) -> &mut Form {
    s.export.dialog.as_mut().expect("the dialog is open")
}

impl Form {
    /// The options as the fields have them.
    fn collect(&self) -> ExportOptions {
        ExportOptions {
            title: self.title.text.clone(),
            description: self.description.text.clone(),
            author: self.author.text.clone(),
            language: self.language.text.clone(),
            url: self.url.text.clone(),
            social_image: self.social_image.text.clone(),
            footer: self.footer.text.clone(),
            css: self.css.text.clone(),
            ..self.options.clone()
        }
    }

    #[cfg(test)]
    pub(super) fn password(&self) -> &str {
        &self.password.text
    }

    fn checked(&self) -> Result<(ExportOptions, String), String> {
        let options = self.collect().validate()?;
        let password = if options.password_protected {
            self.password.text.clone()
        } else {
            String::new()
        };
        if options.password_protected && length(&password) < 8 {
            return Err("Use a password of at least 8 characters.".into());
        }
        Ok((options, password))
    }
}

/// The Export button: check the options, ask where to write, then write on a worker.
pub fn export(s: &mut State, tx: &mut Tx) {
    let Some(dialog) = s.export.dialog.as_mut() else {
        return;
    };
    if dialog.busy {
        return;
    }
    dialog.error = None;
    let options = match dialog.checked() {
        Ok((options, _)) => options,
        Err(err) => {
            dialog.error = Some(err);
            return;
        }
    };
    if options.single_file {
        let name = dialog.root.file_name().map_or("Workspace".into(), |name| {
            name.to_string_lossy().into_owned()
        });
        let picker = FileDialogOptions {
            title: "Export as HTML".into(),
            file_name: Some(format!("{name}.html")),
            confirm_label: Some("Export".into()),
            ..Default::default()
        }
        .filter("HTML", &["html"]);
        tx.save_file(picker, |s: &mut State, answer, _| write(s, answer));
    } else {
        let picker = FileDialogOptions {
            title: "Choose export folder".into(),
            confirm_label: Some("Export here".into()),
            ..Default::default()
        };
        tx.open_folder(picker, |s: &mut State, answer, _| write(s, answer));
    }
}

fn write(s: &mut State, answer: Result<Option<PathBuf>, impl std::fmt::Display>) {
    if s.export.pending() || s.export.dialog.is_none() {
        return;
    }
    let path = match answer {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(err) => {
            form(s).error = Some(format!("Couldn’t open the export picker. {err}"));
            return;
        }
    };
    // Read the workspace now, so what was typed while the picker was open is included.
    let Some(workspace) = Workspace::snapshot(s) else {
        return;
    };
    let dialog = form(s);
    if workspace.root != dialog.root {
        dialog.error = Some("The workspace changed during export. Export again.".into());
        return;
    }
    let (options, password) = match dialog.checked() {
        Ok(checked) => checked,
        Err(err) => {
            dialog.error = Some(err);
            return;
        }
    };
    let store = dialog.store.clone().filter(|_| dialog.warning.is_none());
    let mut kept = options.clone();
    if let Some(graph) = dialog.kept_graph {
        kept.graph = graph;
    }
    dialog.busy = true;
    start_worker(s, move || {
        let protected = !password.is_empty();
        let single = options.single_file;
        let site = workspace.build(options, protected)?;
        let pages = site.pages.len();
        let written = if single {
            let html = site.single(&password)?;
            hibi_workspace::write_atomic(&path, &html).map_err(|err| err.to_string())?;
            path
        } else {
            site.write_folder(&path, &password)?
        };
        // The export succeeded even if the options can't be kept.
        let saved = store.is_some_and(|store| store.save(&kept).is_ok());
        Ok(Done::Site {
            unsaved: (!saved).then(|| {
                format!(
                    "Exported {pages} {} to {}. Export options were not saved.",
                    if pages == 1 { "page" } else { "pages" },
                    written.display()
                )
            }),
        })
    });
}

fn choose_image(s: &mut State, tx: &mut Tx, key: &'static str) {
    let picker = FileDialogOptions {
        title: "Choose site image".into(),
        ..Default::default()
    }
    .filter(
        "Images",
        &["png", "jpg", "jpeg", "gif", "webp", "avif", "svg"],
    );
    if s.export.dialog.is_none() {
        return;
    }
    tx.open_files(picker, move |s: &mut State, answer, _| {
        let Some(dialog) = s.export.dialog.as_mut() else {
            return;
        };
        let path = match answer {
            Ok(Some(paths)) => paths.into_iter().next(),
            Ok(None) => return,
            Err(err) => {
                dialog.error = Some(format!("Couldn’t open the image picker. {err}"));
                return;
            }
        };
        let Some(path) = path else { return };
        match data_url(&path) {
            Some(image) => {
                *image_field(&mut dialog.options, key) = image;
                dialog.error = None;
            }
            None => dialog.error = Some("Choose a supported image file.".into()),
        }
    });
}

fn image_field<'a>(options: &'a mut ExportOptions, key: &str) -> &'a mut String {
    if key == "logo" {
        &mut options.logo
    } else {
        &mut options.favicon
    }
}

/// An image file as a `data:` URL, by what its first bytes say it is.
fn data_url(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_IMAGE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE {
        return None;
    }
    let kind = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', ..] => "avif",
        _ => {
            let text = std::str::from_utf8(&bytes).ok()?;
            let text = text.trim_start_matches('\u{feff}').trim_start();
            (text.starts_with('<') && text.contains("<svg")).then_some("svg+xml")?
        }
    };
    Some(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(bytes)
    ))
}

struct View<'a> {
    form: &'a Form,
    k: &'a Kit,
    menus: Vec<El>,
}

impl View<'_> {
    fn label(&self, label: &str, description: &str) -> El {
        let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(
            text(label)
                .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
                .color(self.k.c.text_base),
        );
        if !description.is_empty() {
            copy = copy.child(
                text(description)
                    .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
                    .color(self.k.c.text_muted)
                    .wrap(),
            );
        }
        copy
    }

    fn setting(&self, key: &str, label: &str, description: &str, control: El) -> El {
        row()
            .key(format!("setting-{key}"))
            .w_full()
            .min_h(32.0)
            .gap(metrics::SPACE_4)
            .center_y()
            .child(self.label(label, description))
            .child(control)
    }

    fn input(
        &self,
        key: &'static str,
        label: &'static str,
        placeholder: &str,
        edit: &TextEdit,
        field: fn(&mut Form) -> &mut TextEdit,
    ) -> El {
        let input = TextInput::new(edit)
            .label(label)
            .placeholder(placeholder)
            .width(Some(280.0))
            .on_edit(move |s: &mut State| field(form(s)))
            .on_submit(export)
            .build(self.k)
            .key(key);
        self.setting(key, label, "", input)
    }

    fn toggle(
        &self,
        key: &'static str,
        label: &'static str,
        description: &str,
        on: bool,
        disabled: bool,
        flip: fn(&mut Form),
    ) -> El {
        let mut switch = Switch::new(on).label(label).hide_label();
        if !disabled {
            switch = switch.on_toggle_tx(move |s: &mut State, _: &mut Tx| flip(form(s)));
        }
        let mut switch = switch.build(self.k).key(key);
        if disabled {
            switch = switch.disabled(true);
        }
        self.setting(key, label, description, switch)
    }

    #[allow(clippy::too_many_arguments)]
    fn select(
        &mut self,
        key: &'static str,
        label: &'static str,
        description: &str,
        options: Vec<(String, String)>,
        current: &str,
        state: fn(&mut Form) -> &mut SelectState,
        open: &SelectState,
        choose: fn(&mut Form, &str),
    ) -> El {
        let options: Vec<SelectOption> = options
            .into_iter()
            .map(|(id, label)| SelectOption::new(id, label))
            .collect();
        let select = Select::options(key, options)
            .label(label)
            .current(Some(current))
            .appearance(SelectAppearance::Field)
            .width(220.0)
            .open_state(open, move |s: &mut State| state(form(s)))
            .on_choose(move |s: &mut State, id: &str, _: &mut Tx| choose(form(s), id));
        let select = crate::ui::select(select, self.k, &mut self.menus);
        self.setting(key, label, description, select)
    }

    /// Electron's disclosure: a heading that shows or hides its rows.
    fn section(&self, section: Section, title: &'static str, rows: Vec<El>) -> El {
        let open = self.form.open.contains(&section);
        let key = format!("export-section-{section:?}").to_lowercase();
        let header = row()
            .key(key.clone())
            .role("button")
            .label(title)
            .focusable(true)
            .expanded(open)
            .w_full()
            .h(28.0)
            .gap(metrics::SPACE_2)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .hover(self.k.c.hover)
            .child(
                icon(
                    if open {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    },
                    metrics::ICON_SIZE,
                )
                .color(self.k.c.icon_muted)
                .a11y_hidden(),
            )
            .child(text(title).font(UI).color(self.k.c.text_base))
            .on_press(move |s: &mut State, _: &mut Tx| {
                let open = &mut form(s).open;
                if !open.remove(&section) {
                    open.insert(section);
                }
            });
        col()
            .key(format!("{key}-group"))
            .w_full()
            .gap(metrics::SPACE_3)
            .child(header)
            .children(open.then(|| {
                col()
                    .key(format!("{key}-rows"))
                    .w_full()
                    .gap(metrics::SPACE_3)
                    .children(rows)
            }))
    }

    fn notice(&self, key: &str, title: &str, message: &str, danger: bool) -> El {
        let state = if danger {
            &self.k.c.danger
        } else {
            &self.k.c.warning
        };
        let mut notice = col()
            .key(key)
            .w_full()
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_3)
            .gap(2.0)
            .fill(state.bg)
            .border(1.0, state.border)
            .radius(metrics::RADIUS_CONTROL)
            .role(if danger { "alert" } else { "status" })
            .label(format!("{title} {message}").trim().to_owned())
            .child(
                text(title)
                    .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
                    .color(self.k.c.text_base)
                    .wrap(),
            );
        if !message.is_empty() {
            notice = notice.child(text(message).font(UI).color(self.k.c.text_base).wrap());
        }
        notice
    }

    fn image(&self, key: &'static str, label: &'static str, value: &str) -> El {
        let mut control = row().gap(metrics::SPACE_2).center_y();
        if !value.is_empty() {
            control = control.child(
                text("Chosen")
                    .font(UI)
                    .color(self.k.c.text_muted)
                    .key(format!("export-{key}-chosen")),
            );
        }
        control = control.child(
            Button::new("Choose image…")
                .on_press(move |s: &mut State, tx: &mut Tx| choose_image(s, tx, key))
                .build(self.k)
                .label(format!("Choose {key}"))
                .key(format!("export-{key}")),
        );
        if !value.is_empty() {
            control = control.child(
                Button::new("Remove")
                    .on_press(move |s: &mut State, _: &mut Tx| {
                        image_field(&mut form(s).options, key).clear();
                    })
                    .build(self.k)
                    .label(format!("Remove {key}"))
                    .key(format!("export-{key}-remove")),
            );
        }
        self.setting(key, label, "", control)
    }

    fn theme(&mut self, appearance: Appearance) -> El {
        let form = self.form;
        let (key, label, current, open): (_, _, _, &SelectState) = match appearance {
            Appearance::Light => (
                "export-light",
                "Light theme",
                form.options.theme.light.clone(),
                &form.light,
            ),
            Appearance::Dark => (
                "export-dark",
                "Dark theme",
                form.options.theme.dark.clone(),
                &form.dark,
            ),
        };
        let mut schemes: Vec<(String, String)> = hibi_theme::BUNDLED
            .iter()
            .filter(|scheme| scheme.appearance == appearance)
            .map(|scheme| (scheme.id.into(), scheme.name.into()))
            .collect();
        // An addon colorscheme chosen in Electron stays chosen.
        if !schemes.iter().any(|(id, _)| *id == current) {
            schemes.push((current.clone(), current.clone()));
        }
        match appearance {
            Appearance::Light => self.select(
                key,
                label,
                "",
                schemes,
                &current,
                |f| &mut f.light,
                open,
                |f, id| f.options.theme.light = id.into(),
            ),
            Appearance::Dark => self.select(
                key,
                label,
                "",
                schemes,
                &current,
                |f| &mut f.dark,
                open,
                |f, id| f.options.theme.dark = id.into(),
            ),
        }
    }

    fn body(&mut self) -> El {
        let form = self.form;
        let options = &form.options;
        let locked = options.password_protected;
        let mut body = col().w_full().gap(metrics::SPACE_4);
        if let Some(warning) = form.warning {
            body = body.child(self.notice(
                "export-warning",
                "Saved export options unavailable",
                warning,
                false,
            ));
        }
        body = body.child(
            col()
                .w_full()
                .gap(metrics::SPACE_3)
                .child(
                    self.input("export-title", "Site title", "", &form.title, |f| {
                        &mut f.title
                    }),
                )
                .child(self.input(
                    "export-description",
                    "Description",
                    "",
                    &form.description,
                    |f| &mut f.description,
                ))
                .child(self.toggle(
                    "export-singleFile",
                    "Single HTML file",
                    if options.single_file {
                        "One file with hash-based links."
                    } else {
                        "A folder with clean URLs and a separate HTML page for each document."
                    },
                    options.single_file,
                    false,
                    |f| f.options.single_file = !f.options.single_file,
                )),
        );
        if !options.single_file {
            body = body.child(self.notice(
                "export-experimental",
                "Static-folder export is experimental.",
                "",
                false,
            ));
        }

        let mode = self.select(
            "export-mode",
            "Appearance",
            "",
            Mode::ALL
                .map(|mode| (mode.id().to_owned(), mode.label().to_owned()))
                .into(),
            options.theme.mode.id(),
            |f| &mut f.mode,
            &form.mode,
            |f, id| {
                if let Some(mode) = Mode::parse(id) {
                    f.options.theme.mode = mode;
                }
            },
        );
        let branding = vec![
            self.image("logo", "Logo", &options.logo),
            self.image("favicon", "Favicon", &options.favicon),
            mode,
            self.theme(Appearance::Light),
            self.theme(Appearance::Dark),
            self.toggle(
                "export-lockTheme",
                "Lock theme",
                "Use these colors without showing the appearance picker.",
                options.lock_theme,
                false,
                |f| f.options.lock_theme = !f.options.lock_theme,
            ),
            self.toggle(
                "export-graph",
                "Include graph",
                "",
                options.graph,
                false,
                |f| {
                    f.options.graph = !f.options.graph;
                    f.kept_graph = None;
                },
            ),
        ];
        body = body.child(self.section(Section::Branding, "Branding and appearance", branding));

        let mut homes = vec![(String::new(), "Automatic".to_owned())];
        if !options.home_page.is_empty() && !form.pages.contains(&options.home_page) {
            homes.push((
                options.home_page.clone(),
                format!("{} (missing)", options.home_page),
            ));
        }
        homes.extend(form.pages.iter().map(|page| (page.clone(), page.clone())));
        let home = self.select(
            "export-homePage",
            "Home page",
            "Visitors see this page first.",
            homes,
            &options.home_page,
            |f| &mut f.home,
            &form.home,
            |f, id| f.options.home_page = id.into(),
        );
        let width = self.select(
            "export-contentWidth",
            "Page width",
            "",
            vec![
                ("normal".into(), "Standard".into()),
                ("wide".into(), "Wide".into()),
            ],
            if options.wide { "wide" } else { "normal" },
            |f| &mut f.width,
            &form.width,
            |f, id| f.options.wide = id == "wide",
        );
        let layout = vec![
            home,
            width,
            self.toggle(
                "export-outline",
                "Page outline",
                "List the headings on each page.",
                options.outline,
                false,
                |f| f.options.outline = !f.options.outline,
            ),
            self.toggle(
                "export-pagination",
                "Previous and next links",
                "Link each page to its neighbors in the navigation.",
                options.pagination,
                false,
                |f| f.options.pagination = !f.options.pagination,
            ),
            self.input(
                "export-footer",
                "Footer text",
                "© 2026 Your name",
                &form.footer,
                |f| &mut f.footer,
            ),
        ];
        body = body.child(self.section(Section::Layout, "Layout and navigation", layout));

        let search = vec![
            self.input(
                "export-url",
                "Site URL",
                "https://example.com/docs/",
                &form.url,
                |f| &mut f.url,
            ),
            self.input(
                "export-socialImage",
                "Social image URL",
                "https://example.com/preview.png",
                &form.social_image,
                |f| &mut f.social_image,
            ),
            self.input("export-author", "Author", "", &form.author, |f| {
                &mut f.author
            }),
            self.input("export-language", "Language", "en", &form.language, |f| {
                &mut f.language
            }),
            self.toggle(
                "export-autoSeo",
                "Automatic SEO",
                "Generate page descriptions and structured data.",
                options.auto_seo,
                false,
                |f| f.options.auto_seo = !f.options.auto_seo,
            ),
            self.toggle(
                "export-indexing",
                "Allow search indexing",
                "",
                options.indexing && !locked,
                locked,
                |f| f.options.indexing = !f.options.indexing,
            ),
        ];
        body = body.child(self.section(Section::Search, "Search and sharing", search));

        let mut protection = vec![self.toggle(
            "export-protect",
            "Require a password",
            "",
            locked,
            false,
            |f| f.options.password_protected = !f.options.password_protected,
        )];
        if locked {
            let input = TextInput::new(&form.password)
                .label("Password")
                .secure()
                .width(Some(280.0))
                .on_edit(|s: &mut State| &mut self::form(s).password)
                .on_submit(export)
                .build(self.k)
                .key("export-password");
            protection.push(self.setting("export-password", "Password", "", input));
            protection.push(self.notice(
                "export-protected",
                "Protected sites cannot be indexed.",
                "The content is encrypted. Protected sites use hash-based links.",
                false,
            ));
        }
        body = body.child(self.section(Section::Password, "Password protection", protection));

        let css = col()
            .w_full()
            .gap(metrics::SPACE_2)
            .child(text("Custom CSS").font(UI).color(self.k.c.text_base))
            .child(
                TextArea::new(&form.css)
                    .label("Custom CSS")
                    .rows(8)
                    .return_inserts_newline(true)
                    .on_edit(|s: &mut State| &mut self::form(s).css)
                    .build(self.k)
                    .key("export-css"),
            );
        body = body.child(self.section(Section::Css, "CSS overrides", vec![css]));
        if let Some(error) = &form.error {
            body = body.child(self.notice("export-error", "Could not export", error, true));
        }
        body
    }
}

pub fn overlay(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let Some(form) = &s.export.dialog else {
        return;
    };
    let mut view = View {
        form,
        k,
        menus: Vec::new(),
    };
    let body = view.body();
    let footer = row().w_full().justify_end().child(
        Button::new(if form.busy { "Exporting…" } else { "Export" })
            .variant(ButtonVariant::Submit)
            .disabled(form.busy)
            .on_press(export)
            .build(k)
            .key("export-run"),
    );
    Dialog::new("export-options", "Export workspace")
        .open(true)
        .width(600.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .close_disabled(form.busy)
        .footer(footer)
        .on_close_tx(close)
        .child(body)
        .build(k, overlays);
    overlays.append(&mut view.menus);
}

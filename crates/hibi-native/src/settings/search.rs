//! The search field above the settings categories (`SettingsScreen.tsx`, `settings-index.ts`).
//!
//! Typing replaces the category list with the settings that match every word, grouped by page.
//! Picking one opens its page and scrolls to its row. The hotkey filter on the Hotkeys page is a
//! separate field that narrows that page's own list.

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, Key, KeyEvent, TextStyle, Tx, col, icon, text};
use rune_kit::shell::SidebarRow;
use rune_kit::{Kit, TextInput};

use super::{Section, nav_row, nest};
use crate::session::State;
use crate::{SANS, color, commands, icons, ui};

/// The search field's key.
pub const FIELD: &str = "settings-search";

/// One row the search can find. `key` is the element key of the row on its page.
struct Entry {
    section: Section,
    key: String,
    label: String,
    keywords: String,
}

fn entry(section: Section, key: &str, label: &str, keywords: &str) -> Entry {
    Entry {
        section,
        key: key.into(),
        label: label.into(),
        keywords: keywords.into(),
    }
}

/// Every searchable row, in page order. A page that gains a row lists it here.
fn index() -> Vec<Entry> {
    let mut entries = vec![
        entry(
            Section::Workspace,
            "setting-reopen-workspace",
            "Reopen last workspace",
            "startup launch open recent folder",
        ),
        entry(
            Section::Workspace,
            "setting-show-all-files",
            "Show all files in sidebar",
            "hidden types explorer",
        ),
        entry(
            Section::Workspace,
            "setting-committer",
            "Committer for backups",
            "git author name email commit",
        ),
        entry(
            Section::Workspace,
            "setting-copy-settings",
            "Copy settings",
            "nix json config file dotfiles home manager export",
        ),
        entry(
            Section::Dependencies,
            "setting-typst",
            "Typst",
            "compiler path program install",
        ),
        entry(
            Section::Dependencies,
            "setting-tectonic",
            "Tectonic",
            "latex tex compiler path program install",
        ),
        entry(
            Section::Dependencies,
            "setting-pandoc",
            "Pandoc",
            "org rst asciidoc djot mediawiki textile creole path program install",
        ),
        entry(
            Section::Editor,
            "setting-spell-check",
            "Spell check",
            "spelling dictionary writing",
        ),
        entry(
            Section::Editor,
            "setting-inline-title",
            "Editable page title",
            "filename rename header title obsidian writing",
        ),
        entry(
            Section::Editor,
            "setting-markdown-markers",
            "Show Markdown markers",
            "syntax formatting hints writing",
        ),
        entry(
            Section::Editor,
            "setting-tab-indent",
            "Tab key indents",
            "keyboard focus indentation writing",
        ),
        entry(
            Section::Editor,
            "setting-formatting-toolbar",
            "Formatting toolbar",
            "markdown bold heading lists",
        ),
        entry(
            Section::Editor,
            "setting-slash-commands",
            "Slash commands",
            "markdown insert suggestions blocks",
        ),
        entry(
            Section::Editor,
            "setting-indent-unit",
            "Indent with",
            "tabs spaces indentation writing",
        ),
        entry(
            Section::Editor,
            "setting-tab-limit",
            "Tab limit",
            "close old tabs maximum automatically",
        ),
        entry(
            Section::Workspace,
            "setting-autosave-enabled",
            "Autosave",
            "saving drafts files",
        ),
        entry(
            Section::Workspace,
            "setting-autosave-delay",
            "Save after",
            "autosave delay seconds wait",
        ),
        entry(
            Section::Workspace,
            "setting-keep-recovery",
            "Keep unsaved text for recovery",
            "crash restore copies unsaved privacy",
        ),
        entry(
            Section::Workspace,
            "setting-recovery-days",
            "Delete unclaimed copies after",
            "recovery retention expire",
        ),
        entry(
            Section::Workspace,
            "setting-recovery-megabytes",
            "Recovery copies size limit",
            "recovery storage disk space",
        ),
        entry(
            Section::Workspace,
            "setting-recovery-open",
            "Open unsaved text at launch",
            "recovery restore startup",
        ),
        entry(
            Section::Editor,
            "setting-keep-undo",
            "Keep undo history",
            "save persist past versions redo history",
        ),
        entry(
            Section::Editor,
            "setting-clear-undo",
            "Clear undo history",
            "delete remove steps privacy",
        ),
        entry(
            Section::Editor,
            "setting-keybindings",
            "Keybindings",
            "keyboard vim helix modal editing",
        ),
        entry(
            Section::Editor,
            "setting-modal-insert",
            "Start in Insert mode",
            "vim helix normal insert",
        ),
        entry(
            Section::Editor,
            "setting-modal-status",
            "Show the mode",
            "vim helix normal insert visual select status bar",
        ),
        entry(
            Section::Editor,
            "setting-default-view",
            "Default view",
            "normal side-by-side source layout",
        ),
        entry(
            Section::Editor,
            "setting-sync-preview-scroll",
            "Sync preview scrolling",
            "side-by-side source linked layout",
        ),
        entry(
            Section::Editor,
            "setting-editor-padding",
            "Content padding",
            "margin width layout",
        ),
        entry(
            Section::Appearance,
            "mode-row",
            "Appearance",
            "light dark system match computer",
        ),
        entry(
            Section::Appearance,
            "light-row",
            "Light colorscheme",
            "theme colors",
        ),
        entry(
            Section::Appearance,
            "dark-row",
            "Dark colorscheme",
            "theme colors",
        ),
        entry(
            Section::Appearance,
            "setting-lowercase-interface",
            "Lowercase interface",
            "interface text casing lowercase sentence",
        ),
        entry(
            Section::Appearance,
            "setting-hide-md-extensions",
            "Hide .md extensions",
            "markdown extension filename tabs sidebar",
        ),
        entry(
            Section::Appearance,
            "setting-hide-md-icons",
            "Hide .md file icons",
            "markdown icon tabs sidebar clean",
        ),
        entry(
            Section::Appearance,
            "setting-status-bar",
            "Status bar",
            "window words characters",
        ),
        entry(
            Section::Appearance,
            "setting-focus-outlines",
            "Focus outlines",
            "keyboard border",
        ),
        entry(
            Section::Appearance,
            "setting-smooth-cursor",
            "Smooth cursor",
            "caret blink animation",
        ),
        entry(
            Section::Appearance,
            "setting-zen-mode",
            "Zen mode",
            "focus distraction free window",
        ),
    ];
    for info in commands::all() {
        entries.push(entry(
            Section::Hotkeys,
            &format!("hotkey-row-{}", info.id),
            info.name,
            info.category,
        ));
    }
    entries
}

/// The row of its page that each general setting is, for naming a setting away from the page.
const ROWS: [(&str, &str); 36] = [
    ("colorscheme.mode", "mode-row"),
    ("colorscheme.light", "light-row"),
    ("colorscheme.dark", "dark-row"),
    ("autosave.enabled", "setting-autosave-enabled"),
    ("autosave.delay", "setting-autosave-delay"),
    ("recovery.keep", "setting-keep-recovery"),
    ("recovery.days", "setting-recovery-days"),
    ("recovery.megabytes", "setting-recovery-megabytes"),
    ("recovery.openAtLaunch", "setting-recovery-open"),
    ("startup.reopenWorkspace", "setting-reopen-workspace"),
    ("editor.spellCheck", "setting-spell-check"),
    ("editor.inlineTitle", "setting-inline-title"),
    ("editor.markdownMarkers", "setting-markdown-markers"),
    ("editor.formattingToolbar", "setting-formatting-toolbar"),
    ("editor.slashCommands", "setting-slash-commands"),
    ("editor.keybindings", "setting-keybindings"),
    ("editor.vimStartInInsert", "setting-modal-insert"),
    ("editor.vimStatus", "setting-modal-status"),
    ("editor.keepUndoHistory", "setting-keep-undo"),
    ("editor.defaultView", "setting-default-view"),
    ("editor.syncPreviewScrolling", "setting-sync-preview-scroll"),
    ("editor.smoothCursor", "setting-smooth-cursor"),
    ("editor.tabIndents", "setting-tab-indent"),
    ("editor.indent", "setting-indent-unit"),
    ("editor.padding", "setting-editor-padding"),
    ("editor.tabLimit", "setting-tab-limit"),
    ("workspace.showAllFiles", "setting-show-all-files"),
    ("tools.typst", "setting-typst"),
    ("tools.tectonic", "setting-tectonic"),
    ("tools.pandoc", "setting-pandoc"),
    ("window.statusBar", "setting-status-bar"),
    ("window.focusOutlines", "setting-focus-outlines"),
    ("window.lowercaseUi", "setting-lowercase-interface"),
    ("window.hideMdExtensions", "setting-hide-md-extensions"),
    ("window.hideMdIcons", "setting-hide-md-icons"),
    ("backups.committer", "setting-committer"),
];

/// The page a general setting is on and what its row is called there.
pub(super) fn named(key: &str) -> Option<(Section, String)> {
    let (_, row) = ROWS.iter().find(|(setting, _)| *setting == key)?;
    let entry = index().into_iter().find(|entry| entry.key == *row)?;
    Some((entry.section, entry.label))
}

fn terms(s: &State) -> Vec<String> {
    s.ui.search
        .text
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

pub fn active(s: &State) -> bool {
    !terms(s).is_empty()
}

/// The matches, grouped by page in sidebar order.
fn matches(s: &State) -> Vec<(Section, Vec<Entry>)> {
    let terms = terms(s);
    let mut found = Vec::new();
    for section in Section::ALL {
        let matched = |e: &Entry| {
            let haystack = format!("{} {} {}", section.label(), e.label, e.keywords).to_lowercase();
            terms.iter().all(|t| haystack.contains(t))
        };
        let mut hits: Vec<Entry> = index()
            .into_iter()
            .filter(|e| e.section == section)
            .collect();
        // A child that matches brings its parent, so it makes sense.
        let parents: Vec<&str> = hits
            .iter()
            .filter(|e| matched(e))
            .filter_map(|e| nest::parent_of(&e.key))
            .collect();
        hits.retain(|e| matched(e) || parents.contains(&e.key.as_str()));
        if !hits.is_empty() {
            found.push((section, hits));
        }
    }
    found
}

pub fn field(s: &State, k: &Kit) -> El {
    TextInput::new(&s.ui.search)
        .label("Search settings")
        .placeholder("Search settings…")
        .width(None)
        .on_edit(|s: &mut State| &mut s.ui.search)
        .on_key_preview(|s: &mut State, event: &KeyEvent, _: &mut Tx| {
            // Escape clears the query, as in Electron, and leaves the page alone.
            if event.key == Key::Escape && active(s) {
                s.ui.search = Default::default();
                s.ui.picked = None;
                return true;
            }
            false
        })
        .build(k)
        .key(FIELD)
}

fn pick(s: &mut State, section: Section, key: &str, tx: &mut Tx) {
    super::show(s, section);
    s.ui.picked = Some((section, key.to_owned()));
    // A hotkey filter would hide the row, so it gives way.
    s.ui.hotkey_filter = Default::default();
    // A child that is closed up has no place to scroll to, so its parent is shown.
    let row = match nest::parent_of(key) {
        Some(parent) if !nest::is_open(s, parent) => parent,
        _ => key,
    };
    tx.scroll_into_view_in("settings-content", row.to_owned());
}

/// The sidebar rows for the current query: a muted page heading over each page's matches.
pub fn results(s: &State, theme: &Colors, k: &Kit) -> Vec<El> {
    let found = matches(s);
    if found.is_empty() {
        let muted = color(theme.muted);
        return vec![
            col()
                .key("settings-search-empty")
                .w_full()
                .items_center()
                .gap(metrics::SPACE_2)
                .py(metrics::SPACE_5)
                .child(icon(&icons::SEARCH, 32.0).color(muted).a11y_hidden())
                .child(
                    text("No matching settings")
                        .font(TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0))
                        .color(muted),
                ),
        ];
    }
    let mut out = Vec::new();
    for (section, hits) in found {
        // The page itself is a row too, so a match on its name still reaches it.
        out.push(
            nav_row(section, false, s.ui.prefs.lowercase_ui, k)
                .key(format!("search-section-{}", section.key()))
                .opacity(0.7),
        );
        for hit in hits {
            let key = hit.key.clone();
            let selected = s.ui.picked.as_ref() == Some(&(section, key.clone()));
            let inset = nest::parent_of(&key).map_or(0.0, |_| nest::INDENT);
            let mut row = SidebarRow::new(&hit.label)
                .height(metrics::SIDEBAR_ROW_HEIGHT)
                .selected(selected)
                .on_select(move |s: &mut State, tx: &mut Tx| pick(s, section, &key, tx))
                .build(k)
                .key(format!("search-hit-{}", hit.key))
                .radius(0.0)
                .pl(metrics::SPACE_4 + metrics::SPACE_5 + inset)
                .pr(metrics::SPACE_3);
            if selected {
                row = ui::selected(row, super::SELECTION, k.c.pressed, 0.0);
            }
            out.push(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hibi_workspace::settings::GENERAL;

    #[test]
    fn every_setting_a_person_chooses_has_a_name() {
        for row in GENERAL.iter().filter(|row| !row.setting.state) {
            assert!(named(row.setting.key).is_some(), "{}", row.setting.key);
        }
    }
}

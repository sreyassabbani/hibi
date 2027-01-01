//! Context menus for files, folders, tabs, session notes and workspaces, and the small dialogs
//! their actions ask for. Labels and order follow Electron's `workspace-menu.ts` and the tab menu
//! in `DocumentTabs.tsx`.

use std::{ops::Range, path::PathBuf};

use hibi_theme::metrics;
use rune::{El, PointerPress, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, MenuEntry, MenuItem, TextInput, context_menu};

use crate::moves::{Queue, leaf, selected_roots};
use crate::session::{Origin, State, Tab};
use crate::{UI, editing, formatting, ui};

const DESTINATION: &str = "destination-path";
const LINK_ADDRESS: &str = "link-address";

/// What a menu was opened on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A workspace file or folder, by its path from the root.
    Entry(String),
    /// Several of them, selected together.
    Group(Vec<String>),
    /// The empty space below the workspace tree.
    Root,
    Tab(Tab),
    TabGroup(usize),
    /// Several tabs, selected together.
    Tabs(Vec<Tab>),
    /// Several session notes, selected together.
    Notes(Vec<usize>),
    Formatting(usize),
    RightSidebar,
    /// A session note, by index.
    Note(usize),
    /// The inline page title above an open note.
    Title(usize),
    /// A folder in the list of known workspaces.
    Workspace(PathBuf),
    /// A folder's Backups row in Settings.
    Backups(PathBuf),
    /// A file left out of backups because it looks like a secret, by its path from the root.
    BackupSecret(String),
}

/// A question an action asks before it runs.
enum Prompt {
    Link(Box<LinkPrompt>),
    CreateLink(crate::destinations::NewNote),
    Place {
        /// The entry, or the selected entries of a group.
        paths: Vec<String>,
        copy: bool,
        destination: Box<TextEdit>,
        error: Option<String>,
    },
    Trash {
        paths: Vec<String>,
    },
    /// A vault with automatic link updates off asks before each move.
    Links(Queue),
}

struct LinkPrompt {
    index: usize,
    model: u64,
    revision: u64,
    selection: Range<usize>,
    image: bool,
    label: TextEdit,
    address: TextEdit,
}

#[derive(Default)]
pub struct Menus {
    menu: Option<(Target, PointerPress)>,
    prompt: Option<Prompt>,
    danger_hovered: bool,
    /// The list of groups in a tab's menu is out.
    submenu: bool,
}

impl Menus {
    pub fn is_open(&self) -> bool {
        self.menu.is_some() || self.prompt.is_some()
    }
}

pub fn open(s: &mut State, target: Target, at: PointerPress) {
    s.menus.menu = Some((target, at));
    s.menus.danger_hovered = false;
    s.menus.submenu = false;
}

pub fn format_link(s: &mut State, image: bool, tx: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    let edit = &s.notes[index].edit;
    let selection = editing::selection(edit);
    let label = edit.text[selection.clone()]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    s.menus.prompt = Some(Prompt::Link(Box::new(LinkPrompt {
        index,
        model: edit.model_id(),
        revision: edit.content_revision(),
        selection,
        image,
        label: TextEdit::new(&label),
        address: TextEdit::new(""),
    })));
    tx.focus_when_shown(LINK_ADDRESS, false);
}

fn ask_place(s: &mut State, paths: Vec<String>, copy: bool, tx: &mut Tx) {
    // One entry is asked for its new path, a group for the folder to go into.
    let suggested = match paths.as_slice() {
        [path] => path.as_str(),
        [first, ..] => first.rsplit_once('/').map_or("", |(parent, _)| parent),
        [] => return,
    };
    s.menus.prompt = Some(Prompt::Place {
        destination: Box::new(TextEdit::new(suggested)),
        paths,
        copy,
        error: None,
    });
    tx.focus_when_shown(DESTINATION, false);
}

const UPDATE_LINKS: &str = "links-update";

pub fn ask_about_links(s: &mut State, queue: Queue, tx: &mut Tx) {
    s.menus.prompt = Some(Prompt::Links(queue));
    tx.focus_when_shown(UPDATE_LINKS, false);
}

/// Runs the waiting move, with or without its link updates.
fn answer_links(s: &mut State, update: bool, tx: &mut Tx) {
    let Some(Prompt::Links(queue)) = s.menus.prompt.take() else {
        return;
    };
    s.focus_active(tx);
    if let Err(stopped) = s.run_moves(queue, Some(update), tx) {
        s.error = Some(stopped.message);
    }
}

fn links_dialog(k: &Kit, overlays: &mut Vec<El>) {
    let keep = Button::new("Leave links unchanged")
        .on_press(|s: &mut State, tx: &mut Tx| answer_links(s, false, tx))
        .build(k)
        .key("links-keep");
    let update = Button::new("Update links")
        .variant(ButtonVariant::Contrast)
        .on_press(|s: &mut State, tx: &mut Tx| answer_links(s, true, tx))
        .build(k)
        .key(UPDATE_LINKS)
        .default_button();
    Dialog::alert("links-prompt", "Update links to this file?")
        .description("Automatic link updates are off for this vault.")
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(|s: &mut State, tx: &mut Tx| answer_links(s, false, tx))
        .child(
            row()
                .w_full()
                .padding(metrics::SPACE_4)
                .gap(metrics::SPACE_2)
                .justify_end()
                .child(keep)
                .child(update),
        )
        .build(k, overlays);
}

type Action = Box<dyn Fn(&mut State, &mut Tx)>;

struct Item {
    key: &'static str,
    label: String,
    disabled: bool,
    danger: bool,
    /// Starts a new group.
    separated: bool,
    run: Action,
    /// Shown beside it instead of running it.
    choices: Vec<Choice>,
}

/// One of the places a tab can go.
struct Choice {
    key: String,
    label: String,
    mark: Option<crate::tab_groups::Tint>,
    run: Action,
}

fn item(
    key: &'static str,
    label: impl Into<String>,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> Item {
    Item {
        key,
        label: label.into(),
        disabled: false,
        danger: false,
        separated: false,
        run: Box::new(run),
        choices: Vec::new(),
    }
}

impl Item {
    fn separated(self) -> Self {
        Self {
            separated: true,
            ..self
        }
    }

    fn disabled(self, disabled: bool) -> Self {
        Self { disabled, ..self }
    }
}

fn wikilinks_item(text: Option<String>) -> Item {
    let none = text.is_none();
    item("copy-wikilinks", "Copy as wikilinks", move |_, tx| {
        if let Some(text) = &text {
            tx.copy(text.clone());
        }
    })
    .disabled(none)
}

/// Opening what a Markdown file links to, when it is one.
fn linked_items(
    s: &State,
    name: &str,
    links: fn(&State, &str) -> Vec<String>,
    from: &str,
) -> Vec<Item> {
    if s.workspace.is_none() || !ui::is_md(name) {
        return Vec::new();
    }
    let open = |instead: bool| {
        let from = from.to_owned();
        move |s: &mut State, tx: &mut Tx| {
            let files = links(s, &from);
            s.open_linked(files, instead, tx);
        }
    };
    vec![
        item("open-linked", "Open linked notes", open(false)),
        item("switch-linked", "Switch to linked notes", open(true)),
    ]
}

fn export_item(chosen: impl Fn(&State) -> Vec<crate::export::Chosen> + 'static) -> Item {
    item("export-pdf", "Export as one PDF…", move |s, tx| {
        let chosen = chosen(s);
        crate::export::notes_pdf(s, chosen, tx);
    })
}

fn entry_items(s: &State, path: &str) -> Vec<Item> {
    let folder = s.is_folder(path);
    let own = |run: fn(&mut State, &str, &mut Tx)| {
        let path = path.to_owned();
        move |s: &mut State, tx: &mut Tx| run(s, &path, tx)
    };
    let mut items = Vec::new();
    if !folder && s.can_split() {
        items.push(item(
            "open-to-right",
            "Open to the right",
            own(State::open_file_right),
        ));
    }
    if folder {
        items.push(item(
            "new-file",
            "New file",
            own(|s, p, tx| s.create_entry(p, false, tx)),
        ));
        items.push(item(
            "new-folder",
            "New folder",
            own(|s, p, tx| s.create_entry(p, true, tx)),
        ));
    }
    if !folder {
        items.push(item(
            "history",
            "Version history…",
            own(crate::history::show_entry),
        ));
    }
    items.extend([
        item("rename", "Rename", own(State::begin_rename)),
        item("duplicate", "Duplicate", own(State::duplicate_entry)),
        item(
            "copy",
            "Copy to…",
            own(|s, p, tx| ask_place(s, vec![p.into()], true, tx)),
        ),
        item(
            "move",
            "Move to…",
            own(|s, p, tx| ask_place(s, vec![p.into()], false, tx)),
        ),
        item(
            "copy-path",
            "Copy relative path",
            own(|s, p, tx| s.copy_path(p, false, tx)),
        ),
        item(
            "copy-absolute-path",
            "Copy absolute path",
            own(|s, p, tx| s.copy_path(p, true, tx)),
        ),
        item("reveal", "Show in Finder", own(State::reveal_entry)),
    ]);
    if !folder {
        items.push(wikilinks_item(s.entry_wikilinks(&[path.to_owned()])).separated());
        items.extend(linked_items(s, path, State::entry_links, path));
    }
    items.extend([Item {
        danger: true,
        ..item(
            "delete",
            "Move to trash",
            own(|s, p, _| {
                s.menus.prompt = Some(Prompt::Trash {
                    paths: vec![p.into()],
                });
            }),
        )
        .separated()
    }]);
    items
}

/// The actions on several selected entries (`workspaceGroupMenuItems`).
fn group_items(s: &State, paths: &[String]) -> Vec<Item> {
    let roots = selected_roots(paths);
    let own = |paths: &[String], run: fn(&mut State, Vec<String>, &mut Tx)| {
        let paths = paths.to_vec();
        move |s: &mut State, tx: &mut Tx| run(s, paths.clone(), tx)
    };
    let mut items = Vec::new();
    if paths.iter().all(|path| !s.is_folder(path)) {
        items.push(item(
            "open",
            "Open",
            own(&roots, |s, p, tx| s.open_entries(&p, tx)),
        ));
    }
    items.extend([
        item(
            "duplicate",
            "Duplicate",
            own(&roots, |s, p, _| s.duplicate_entries(&p)),
        ),
        item(
            "copy",
            "Copy to…",
            own(&roots, |s, p, tx| ask_place(s, p, true, tx)),
        ),
        item(
            "move",
            "Move to…",
            own(&roots, |s, p, tx| ask_place(s, p, false, tx)),
        ),
        item(
            "copy-path",
            "Copy relative paths",
            own(paths, |s, p, tx| s.copy_paths(&p, false, tx)),
        ),
        item(
            "copy-absolute-path",
            "Copy absolute paths",
            own(paths, |s, p, tx| s.copy_paths(&p, true, tx)),
        ),
    ]);
    if paths.iter().all(|path| !s.is_folder(path)) {
        items.push(wikilinks_item(s.entry_wikilinks(paths)));
        let chosen = paths.to_vec();
        items.push(export_item(move |s| s.chosen_entries(&chosen)));
    }
    items.extend([Item {
        danger: true,
        ..item(
            "delete",
            "Move to trash",
            own(&roots, |s, paths, _| {
                s.menus.prompt = Some(Prompt::Trash { paths });
            }),
        )
        .separated()
    }]);
    items
}

fn tab_items(s: &State, tab: Tab) -> Vec<Item> {
    let index = s.tabs.iter().position(|t| *t == tab).unwrap_or(0);
    let count = s.tabs.len();
    let close = |keep: fn(usize, usize) -> bool| {
        move |s: &mut State, tx: &mut Tx| {
            let Some(at) = s.tabs.iter().position(|t| *t == tab) else {
                return;
            };
            s.keep_tabs(tab, |i| keep(i, at), tx);
        }
    };
    let mut items = vec![
        item("close", "Close tab", move |s, tx| {
            s.close_tab(&tab.key(), tx)
        }),
        item("close-others", "Close other tabs", close(|i, at| i == at))
            .separated()
            .disabled(count == 1),
        item(
            "close-right",
            "Close tabs to the right",
            close(|i, at| i <= at),
        )
        .disabled(index + 1 == count),
        item(
            "close-left",
            "Close tabs to the left",
            close(|i, at| i >= at),
        )
        .disabled(index == 0),
        if s.split_of(tab).is_some() {
            item("close-split", "Close split", move |s, tx| {
                s.end_split(tab, tx)
            })
        } else {
            item("split-right", "Split right", move |s, tx| {
                s.split_right(tab, tx)
            })
            .disabled(!s.can_split())
        }
        .separated(),
        item(
            "pin",
            if s.is_pinned(tab) {
                "Unpin tab"
            } else {
                "Pin tab"
            },
            move |s, _| {
                let pinned = !s.is_pinned(tab);
                s.set_pinned(&[tab], pinned);
            },
        )
        .disabled(matches!(tab, Tab::Blank(_))),
        wikilinks_item(s.wikilinks(&[tab])).separated(),
        item("save-tabs", "Save tabs as note…", State::save_tabs_as_note)
            .disabled(s.workspace.is_none()),
    ];
    let after = items.iter().position(|item| item.key == "pin");
    let after = after.map_or(items.len(), |at| at + 1);
    items.splice(after..after, grouping_items(s, &[tab]));
    if let Tab::Note(i) = tab {
        items.push(
            item("history", "Version history…", move |s, tx| {
                crate::history::show_note(s, i, tx)
            })
            .separated(),
        );
        let links = |s: &State, from: &str| {
            from.parse()
                .map_or_else(|_| Vec::new(), |i| s.note_links(i))
        };
        items.extend(linked_items(s, &s.notes[i].title, links, &i.to_string()));
    }
    items.push(reopen_item(s));
    items
}

/// Putting tabs in a group and taking them out.
fn grouping_items(s: &State, tabs: &[Tab]) -> Vec<Item> {
    let tabs = s.unpinned(tabs);
    if tabs.is_empty() {
        return Vec::new();
    }
    let own = |run: fn(&mut State, &[Tab], &mut Tx)| {
        let tabs = tabs.clone();
        move |s: &mut State, tx: &mut Tx| run(s, &tabs, tx)
    };
    let mut choices: Vec<Choice> = s
        .tab_groups()
        .into_iter()
        .filter(|group| !tabs.iter().all(|tab| group.tabs.contains(tab)))
        .map(|group| {
            let (id, tabs) = (group.look.id, tabs.clone());
            Choice {
                key: format!("group-{id}"),
                label: s.group_label(group),
                mark: Some(group.look.tint),
                run: Box::new(move |s, _| s.add_to_group(&tabs, id)),
            }
        })
        .collect();
    let mut items = Vec::new();
    if choices.is_empty() {
        let label = if tabs.len() == 1 {
            "Group tab"
        } else {
            "Group tabs"
        };
        items.push(item("group", label, own(State::group_tabs_together)));
    } else {
        let new = Choice {
            key: "group-new".into(),
            label: "New group".into(),
            mark: None,
            run: Box::new(own(State::group_tabs_together)),
        };
        choices.insert(0, new);
        items.push(Item {
            choices,
            ..item("group", "Add to group", |_, _| {})
        });
    }
    if tabs.iter().any(|&tab| s.group_of(tab).is_some()) {
        items.push(item(
            "ungroup",
            "Remove from group",
            own(|s, tabs, _| s.remove_from_group(tabs)),
        ));
    }
    items
}

fn tab_group_items(s: &State, id: usize) -> Vec<Item> {
    let Some(group) = s.group(id) else {
        return Vec::new();
    };
    let tabs = s.group_tabs(id);
    let others: Vec<Tab> = s
        .tabs
        .iter()
        .copied()
        .filter(|&tab| !tabs.contains(&tab) && !s.is_pinned(tab))
        .collect();
    let fold = if group.look.collapsed {
        "Expand group"
    } else {
        "Collapse group"
    };
    vec![
        item("rename", "Rename group", move |s, tx| s.name_group(id, tx)).separated(),
        item("fold", fold, move |s, tx| s.toggle_group(id, tx)),
        item("new-tab", "New tab in group", move |s, tx| {
            s.new_tab_in_group(id, tx)
        }),
        wikilinks_item(s.wikilinks(&tabs)).separated(),
        item("ungroup", "Ungroup tabs", move |s, _| s.ungroup(id)).separated(),
        item("close", "Close group", move |s, tx| {
            s.close_tabs(&s.group_tabs(id), tx)
        }),
        {
            let none = others.is_empty();
            item("close-others", "Close other tabs", move |s, tx| {
                s.close_tabs(&others, tx)
            })
            .disabled(none)
        },
        reopen_item(s),
    ]
}

fn reopen_item(s: &State) -> Item {
    item("reopen", "Reopen closed tab", State::reopen_closed)
        .separated()
        .disabled(!s.can_reopen())
}

/// The actions on several selected tabs.
fn tabs_items(s: &State, tabs: &[Tab]) -> Vec<Item> {
    let count = tabs.len();
    let close = s.unpinned(tabs);
    let others: Vec<Tab> = (s.tabs.iter().copied())
        .filter(|&tab| !tabs.contains(&tab) && !s.is_pinned(tab))
        .collect();
    let mut items = vec![
        item("close", format!("Close {} tabs", close.len()), {
            let close = close.clone();
            move |s, tx| s.close_tabs(&close, tx)
        })
        .disabled(close.is_empty()),
        item("close-others", "Close other tabs", {
            let others = others.clone();
            move |s, tx| s.close_tabs(&others, tx)
        })
        .disabled(others.is_empty()),
    ];
    if let &[left, right] = tabs
        && !tabs.iter().any(|tab| matches!(tab, Tab::Blank(_)))
    {
        items.push(
            item("split-pair", "Open side by side", move |s, tx| {
                s.split_pair(left, right, tx)
            })
            .separated(),
        );
    }
    let pin = !tabs.iter().all(|&tab| s.is_pinned(tab));
    let pinning = tabs.to_vec();
    items.push(
        item(
            "pin",
            if pin { "Pin tabs" } else { "Unpin tabs" },
            move |s, _| s.set_pinned(&pinning, pin),
        )
        .separated(),
    );
    items.extend(grouping_items(s, tabs));
    items.push(wikilinks_item(s.wikilinks(tabs)).separated());
    // The selection is what the menu is about, and it is what gets saved.
    items.push(
        item("save-tabs", "Save tabs as note…", State::save_tabs_as_note)
            .disabled(s.workspace.is_none()),
    );
    let chosen = tabs.to_vec();
    items.push(export_item(move |s| s.chosen_tabs(&chosen)));
    // Paths only when every selected tab has one.
    let paths: Vec<PathBuf> = tabs.iter().filter_map(|&tab| s.tab_path(tab)).collect();
    if paths.len() == count {
        let joined = (paths.iter())
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        items.push(
            item("copy-absolute-path", "Copy absolute paths", move |_, tx| {
                tx.copy(joined.clone())
            })
            .separated(),
        );
    }
    items.push(reopen_item(s));
    items
}

fn notes_items(s: &State, notes: &[usize]) -> Vec<Item> {
    let open = notes.to_vec();
    let shown: Vec<Tab> = (notes.iter().map(|&i| Tab::Note(i)))
        .filter(|tab| s.tabs.contains(tab))
        .collect();
    let tabs: Vec<Tab> = notes.iter().map(|&i| Tab::Note(i)).collect();
    vec![
        item(
            "open",
            format!("Open {} notes", notes.len()),
            move |s, tx| s.open_notes(&open, tx),
        ),
        item("close", "Close their tabs", {
            let shown = shown.clone();
            move |s, tx| s.close_tabs(&shown, tx)
        })
        .disabled(shown.is_empty()),
        wikilinks_item(s.wikilinks(&tabs)).separated(),
        export_item(move |s| s.chosen_tabs(&tabs)),
    ]
}

fn note_items(s: &State, index: usize) -> Vec<Item> {
    let Some(note) = s.notes.get(index) else {
        return Vec::new();
    };
    let mut items = vec![item("open", "Open", move |s, tx| {
        s.open_note(index);
        s.focus_active(tx);
    })];
    if s.can_split() {
        items.push(item("open-to-right", "Open to the right", move |s, tx| {
            s.open_tab_right(Tab::Note(index), tx)
        }));
    }
    items.push(item("history", "Version history…", move |s, tx| {
        crate::history::show_note(s, index, tx)
    }));
    items.push(item("save-as", "Save as…", move |s, tx| {
        s.save_as(index, tx)
    }));
    if let Origin::File(path) = &note.origin {
        let (copied, shown) = (path.clone(), path.clone());
        items.push(item("copy-absolute-path", "Copy path", move |_, tx| {
            tx.copy(copied.display().to_string());
        }));
        items.push(item("reveal", "Show in Finder", move |s, tx| {
            s.reveal(&shown, tx)
        }));
    }
    if s.tabs.contains(&Tab::Note(index)) {
        items.push(
            item("close", "Close tab", move |s, tx| {
                s.close_tab(&Tab::Note(index).key(), tx);
            })
            .separated(),
        );
    }
    items
}

fn title_items(s: &State, index: usize) -> Vec<Item> {
    let Some(note) = s.notes.get(index) else {
        return Vec::new();
    };
    let mut items = vec![
        item("history", "Version history…", move |s, tx| {
            crate::history::show_note(s, index, tx)
        }),
        item("save-as", "Save as…", move |s, tx| s.save_as(index, tx)).separated(),
    ];
    if let Origin::File(path) = &note.origin {
        if let Some(ws) = &s.workspace
            && let Some(rel) = crate::workspace::relative(&ws.root, path)
        {
            items.push(item("copy-path", "Copy relative path", move |_, tx| {
                tx.copy(rel.clone());
            }));
        }
        let (copied, shown) = (path.clone(), path.clone());
        items.push(item(
            "copy-absolute-path",
            "Copy absolute path",
            move |_, tx| {
                tx.copy(copied.display().to_string());
            },
        ));
        items.push(item("reveal", "Show in Finder", move |s, tx| {
            s.reveal(&shown, tx)
        }));
    }
    items
}

fn items(s: &State, target: &Target) -> (String, Vec<Item>) {
    match target {
        Target::Entry(path) => {
            let name = path.rsplit('/').next().unwrap_or(path);
            (format!("Actions for {name}"), entry_items(s, path))
        }
        Target::Group(paths) => (
            format!("Actions for {} items", paths.len()),
            group_items(s, paths),
        ),
        Target::Root => (
            "Workspace actions".into(),
            vec![
                item("new-file", "New file", |s, tx| {
                    s.create_entry("", false, tx)
                }),
                item("new-folder", "New folder", |s, tx| {
                    s.create_entry("", true, tx)
                }),
                item("reveal", "Show in Finder", |s, tx| s.reveal_entry("", tx)).separated(),
            ],
        ),
        Target::Formatting(count) => (
            "Formatting actions".into(),
            formatting::ACTIONS[*count..]
                .iter()
                .map(|action| {
                    let available = s
                        .active_note()
                        .is_some_and(|index| action.format.enabled(&s.notes[index]));
                    item(action.id, action.label, move |s, tx| {
                        formatting::run(s, action.format, tx)
                    })
                    .disabled(!available)
                })
                .collect(),
        ),
        Target::Backups(root) => {
            let (connected, root) = (root.clone(), root.clone());
            let low = s.ui.prefs.lowercase_ui;
            (
                format!("Actions for the backups of {}", root.display()),
                vec![
                    item(
                        "backups-remote",
                        ui::case(low, "Remote…"),
                        move |s, tx| crate::backups::connect::open(s, connected.clone(), tx),
                    ),
                    item(
                        "backups-committer",
                        ui::case(low, "Commit as…"),
                        crate::settings::ask_committer,
                    ),
                ],
            )
        }
        Target::BackupSecret(path) => {
            let path = path.clone();
            (
                "File left out of backups".into(),
                vec![item("backup-include", "Back up anyway", move |s, tx| {
                    crate::backups::include(s, path.clone(), tx)
                })],
            )
        }
        Target::RightSidebar => (
            "Right sidebar views".into(),
            std::iter::once(item("no-right-view", "No view", |s, tx| {
                crate::sidebar::show_right(s, None, tx)
            }))
            .chain(
                crate::sidebar::View::RIGHT
                    .into_iter()
                    .enumerate()
                    .map(|(i, view)| {
                        let entry = item(view.key(), view.label(), move |s, tx| {
                            crate::sidebar::show_right(s, Some(view), tx)
                        });
                        if i == 0 { entry.separated() } else { entry }
                    }),
            )
            .collect(),
        ),
        Target::TabGroup(id) => ("Tab group actions".into(), tab_group_items(s, *id)),
        Target::Tab(tab) => ("Tab actions".into(), tab_items(s, *tab)),
        Target::Tabs(tabs) => (
            format!("Actions for {} tabs", tabs.len()),
            tabs_items(s, tabs),
        ),
        Target::Notes(notes) => (
            format!("Actions for {} notes", notes.len()),
            notes_items(s, notes),
        ),
        Target::Note(index) => ("Note actions".into(), note_items(s, *index)),
        Target::Title(index) => ("Page actions".into(), title_items(s, *index)),
        Target::Workspace(path) => {
            let (opened, settings_path, shown, forgotten) =
                (path.clone(), path.clone(), path.clone(), path.clone());
            (
                format!("Actions for {}", path.display()),
                vec![
                    item("open", "Open workspace", move |s, tx| {
                        s.switch_workspace(&opened, tx)
                    }),
                    item(
                        "workspace-settings",
                        "Workspace settings…",
                        move |s, tx| crate::settings::open_workspace(s, settings_path.clone(), tx),
                    ),
                    item("reveal", "Show in Finder", move |s, tx| {
                        s.reveal(&shown, tx)
                    }),
                    item("forget", "Remove from list", move |s, _| {
                        s.forget_workspace(&forgotten);
                    })
                    .separated(),
                ],
            )
        }
    }
}

/// Pushes the open menu or dialog into `overlays`.
pub fn overlay(s: &State, theme: &hibi_theme::Colors, k: &Kit, overlays: &mut Vec<El>) {
    let lower = s.ui.prefs.lowercase_ui;
    if let Some((target, at)) = &s.menus.menu {
        let (label, items) = items(s, target);
        let mut menu = context_menu("context", rune::el(), Some(*at))
            .label(ui::case(lower, label))
            .min_width(176.0)
            .max_width(320.0)
            .selected_fill(k.c.danger.bg)
            .on_close(|s: &mut State| s.menus.menu = None);
        if let Target::TabGroup(id) = target {
            menu = menu.custom(crate::tab_groups::swatches(s, *id, theme));
        }
        for Item {
            key,
            label,
            disabled,
            danger,
            separated,
            run,
            choices,
        } in items
        {
            if separated {
                menu = menu.separator_keyed(format!("{key}-separator"));
            }
            let mut choice = MenuItem::new(ui::case(lower, &*label))
                .key(format!("menu-{key}"))
                .danger(danger)
                .aria_disabled(disabled)
                .on_select_tx(move |s: &mut State, tx: &mut Tx| {
                    s.menus.menu = None;
                    run(s, tx);
                });
            if danger && !disabled {
                choice = choice
                    .selected(s.menus.danger_hovered)
                    .on_hover(|s: &mut State, inside, _| s.menus.danger_hovered = inside);
            }
            if !choices.is_empty() {
                let entries = choices.into_iter().map(|choice| {
                    let run = choice.run;
                    let mut entry = MenuItem::new(choice.label)
                        .key(format!("menu-{}", choice.key))
                        .on_select_tx(move |s: &mut State, tx: &mut Tx| {
                            s.menus.menu = None;
                            run(s, tx);
                        });
                    entry = match choice.mark {
                        Some(tint) => entry.lead(crate::tab_groups::menu_mark(tint.color(theme))),
                        None => entry.icon(&crate::icons::PLUS),
                    };
                    MenuEntry::item(entry)
                });
                choice = MenuItem::new(ui::case(lower, label))
                    .key(format!("menu-{key}"))
                    .submenu(entries.collect(), s.menus.submenu)
                    .on_submenu(|s: &mut State, open| s.menus.submenu = open);
            }
            menu = menu.item(choice);
        }
        let menu_k = ui::menu_kit(k);
        menu.build_overlay(&menu_k, overlays);
    }
    match &s.menus.prompt {
        Some(Prompt::Link(prompt)) => link_dialog(prompt, k, overlays),
        Some(Prompt::CreateLink(request)) => {
            let confirm = Button::new("Create note")
                .variant(ButtonVariant::Contrast)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some(Prompt::CreateLink(request)) = s.menus.prompt.take() {
                        request.create(s, tx);
                    }
                })
                .build(k)
                .key("prompt-confirm")
                .default_button();
            let path = ui::path(
                text(request.rel.clone()).font(UI),
                0..request.rel.len(),
                theme,
            );
            Dialog::new("prompt", "Create this note?")
                .open(true)
                .width(400.0)
                .fit()
                .close_button(false)
                .on_close_tx(dismiss)
                .child(path.px(metrics::SPACE_4).w_full())
                .child(footer(confirm, k))
                .build(k, overlays);
        }
        Some(Prompt::Place {
            paths,
            copy,
            destination,
            error,
        }) => place_dialog(paths, *copy, destination, error.as_deref(), k, overlays),
        Some(Prompt::Trash { paths }) => trash_dialog(s, paths, k, overlays),
        Some(Prompt::Links(_)) => links_dialog(k, overlays),
        None => {}
    }
}

pub fn ask_create_link(s: &mut State, request: crate::destinations::NewNote, tx: &mut Tx) {
    s.menus.prompt = Some(Prompt::CreateLink(request));
    tx.focus_when_shown("prompt-confirm", false);
}

pub fn create_link_scene(s: &mut State) {
    s.workspace_scene(false);
    if let Some(ws) = &s.workspace
        && let Ok(request) =
            crate::destinations::NewNote::new(&ws.root, "", "Projects/Hibi/Reading notes", false)
    {
        s.menus.prompt = Some(Prompt::CreateLink(request));
    }
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.menus.prompt = None;
    s.focus_active(tx);
}

fn footer(confirm: El, k: &Kit) -> El {
    row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new("Cancel")
                .on_press(dismiss)
                .build(k)
                .key("prompt-cancel"),
        )
        .child(confirm)
}

fn place(s: &mut State, tx: &mut Tx) {
    let Some(Prompt::Place {
        paths,
        copy,
        destination,
        ..
    }) = &s.menus.prompt
    else {
        return;
    };
    let (paths, copy, to) = (paths.clone(), *copy, destination.text.trim().to_owned());
    // What goes wrong before anything happened stays in the dialog, to be corrected.
    let failed = match paths.as_slice() {
        [path] => s
            .place_entry(path, &to, copy, tx)
            .err()
            .map(|err| err.to_string()),
        _ => {
            let folder = to.trim_end_matches('/');
            let result = if copy {
                s.copy_into(&paths, folder)
            } else {
                s.move_into(&paths, folder, tx)
            };
            match result {
                Err(stopped) if stopped.done > 0 => {
                    dismiss(s, tx);
                    s.error = Some(stopped.message);
                    return;
                }
                result => result.err().map(|stopped| stopped.message),
            }
        }
    };
    match failed {
        // A question about links may have taken this dialog's place.
        None if matches!(s.menus.prompt, Some(Prompt::Links(_))) => {}
        None => dismiss(s, tx),
        Some(message) => {
            if let Some(Prompt::Place { error, .. }) = &mut s.menus.prompt {
                *error = Some(message);
            }
        }
    }
}

fn insert_link(s: &mut State, tx: &mut Tx) {
    let Some(Prompt::Link(prompt)) = &s.menus.prompt else {
        return;
    };
    let address = prompt.address.text.trim();
    if address.is_empty() {
        return;
    }
    let index = prompt.index;
    let edit = &s.notes[index].edit;
    if s.active_note() != Some(index)
        || edit.model_id() != prompt.model
        || edit.content_revision() != prompt.revision
    {
        dismiss(s, tx);
        s.error = Some("The note changed while the dialog was open.".into());
        return;
    }
    let label = prompt.label.text.trim();
    let label = if label.is_empty() && !prompt.image {
        address
    } else {
        label
    };
    let text = formatting::link_text(label, address, prompt.image);
    let cursor = text.len();
    let change = formatting::Change {
        range: prompt.selection.clone(),
        text,
        selection: cursor..cursor,
    };
    s.menus.prompt = None;
    formatting::write(&mut s.notes[index], change);
    formatting::finish(s, index, tx);
}

fn link_dialog(prompt: &LinkPrompt, k: &Kit, overlays: &mut Vec<El>) {
    let input = |edit: &TextEdit, label: &str, address| {
        TextInput::new(edit)
            .label(label)
            .placeholder(label)
            .width(None)
            .on_edit(move |s: &mut State| {
                let Some(Prompt::Link(prompt)) = &mut s.menus.prompt else {
                    unreachable!("the link field outlived its prompt");
                };
                if address {
                    &mut prompt.address
                } else {
                    &mut prompt.label
                }
            })
            .on_submit(insert_link)
            .build(k)
    };
    let (title, label, address) = if prompt.image {
        ("Insert image", "Alt text", "Image path or URL")
    } else {
        ("Insert link", "Link text", "URL or relative path")
    };
    let confirm = Button::new("Insert")
        .variant(ButtonVariant::Contrast)
        .disabled(prompt.address.text.trim().is_empty())
        .on_press(insert_link)
        .build(k)
        .key("prompt-confirm");
    Dialog::new("prompt", title)
        .open(true)
        .width(420.0)
        .fit()
        .close_button(false)
        .on_close_tx(dismiss)
        .child(
            col()
                .w_full()
                .px(metrics::SPACE_4)
                .gap(metrics::SPACE_2)
                .child(input(&prompt.label, label, false).key("link-label"))
                .child(input(&prompt.address, address, true).key(LINK_ADDRESS)),
        )
        .child(footer(confirm, k))
        .build(k, overlays);
}

fn place_dialog(
    paths: &[String],
    copy: bool,
    destination: &TextEdit,
    error: Option<&str>,
    k: &Kit,
    overlays: &mut Vec<El>,
) {
    let verb = if copy { "Copy" } else { "Move" };
    let (name, field, description) = match paths {
        [path] => (
            leaf(path).to_owned(),
            "Destination path",
            "Enter a path within this workspace, including the file or folder name.",
        ),
        _ => (
            format!("{} items", paths.len()),
            "Destination folder",
            "Enter a folder within this workspace. Leave it empty to use the workspace root.",
        ),
    };
    let input = TextInput::new(destination)
        .label(field)
        .width(None)
        .on_edit(|s: &mut State| match &mut s.menus.prompt {
            Some(Prompt::Place { destination, .. }) => destination,
            // The field only exists while its prompt does.
            _ => unreachable!("the destination field outlived its prompt"),
        })
        .on_submit(place)
        .build(k)
        .key(DESTINATION);
    let body = col()
        .w_full()
        .px(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .child(input)
        .children(error.map(|error| {
            text(error)
                .key("prompt-error")
                .role("alert")
                .font(UI)
                .color(k.c.danger.fg)
                .wrap()
        }));
    let confirm = Button::new(verb)
        .variant(ButtonVariant::Contrast)
        .on_press(place)
        .build(k)
        .key("prompt-confirm");
    Dialog::new("prompt", format!("{verb} {name}"))
        .description(description)
        .open(true)
        .width(420.0)
        .fit()
        .close_button(false)
        .on_close_tx(dismiss)
        .child(body)
        .child(footer(confirm, k))
        .build(k, overlays);
}

fn trash_dialog(s: &State, paths: &[String], k: &Kit, overlays: &mut Vec<El>) {
    let folder = paths.iter().any(|path| s.is_folder(path));
    let (name, mut description) = match paths {
        [path] => (
            leaf(path).to_owned(),
            if folder {
                "This includes every file and folder inside it."
            } else {
                "You can recover it from the system trash."
            }
            .to_owned(),
        ),
        _ => (
            format!("{} items", paths.len()),
            if folder {
                "This includes every file and folder inside the selected folders."
            } else {
                "You can recover them from the system trash."
            }
            .to_owned(),
        ),
    };
    if paths.iter().any(|path| s.has_unsaved_under(path)) {
        description.push_str(" Unsaved edits stay open in their tabs so you can save them again.");
    }
    let targets = paths.to_vec();
    let confirm = crate::ui::danger_button(k, "Move to trash")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.menus.prompt = None;
            s.trash_entries(&targets, tx);
        })
        .build(k)
        .key("prompt-confirm");
    Dialog::alert("prompt", format!("Move {name} to trash?"))
        .description(description)
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(dismiss)
        .child(footer(confirm, k))
        .build(k, overlays);
}

/// A capture of a file's menu over the demo workspace.
pub fn scene(s: &mut State) {
    s.workspace_scene(false);
    open(
        s,
        Target::Entry("Projects/Hibi/Roadmap.md".into()),
        PointerPress { x: 120.0, y: 326.0 },
    );
}

/// A capture of the groups a tab can go to.
pub fn add_to_group_scene(s: &mut State) {
    let at = PointerPress { x: 300.0, y: 34.0 };
    open(s, Target::Tab(Tab::Note(0)), at);
    s.menus.submenu = true;
}

pub fn prompt_scene(s: &mut State) {
    s.workspace_scene(false);
    let path = "Projects/Hibi/Roadmap.md".to_owned();
    s.menus.prompt = Some(Prompt::Place {
        destination: Box::new(TextEdit::new(&path)),
        paths: vec![path],
        copy: false,
        error: None,
    });
}

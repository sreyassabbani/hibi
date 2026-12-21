//! Typed fields and raw YAML for the Markdown properties block.
use std::ops::Range;

use hibi_theme::metrics;
use rune::{El, ScrollSpec, TextEdit, Tx, col, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, Select, SelectAppearance, SelectOption, SelectState,
    TextArea, TextInput, shell::SidebarRow,
};

use crate::{State, UI, editing, frontmatter};

const TYPES: [(&str, &str); 5] = [
    ("text", "Text"),
    ("number", "Number"),
    ("boolean", "Boolean"),
    ("list", "List"),
    ("object", "Object"),
];

pub struct Panel {
    note: usize,
    yaml: String,
    fields: Vec<(String, String, String)>,
    editing: Editor,
    error: Option<String>,
}

enum Editor {
    Overview,
    Field {
        existing: Option<String>,
        name: TextEdit,
        value: Box<TextEdit>,
        kind: String,
        choosing: SelectState,
    },
    Yaml(TextEdit),
}

pub fn yaml_range(source: &str, end: usize) -> Option<Range<usize>> {
    if end == 0 {
        return None;
    }
    let start = frontmatter::yaml_start(source);
    let closing = source[..end].rfind(['\r', '\n'])? + 1;
    (start <= closing).then_some(start..closing)
}

pub fn open(s: &mut State, note: usize, tx: &mut Tx) {
    let n = &s.notes[note];
    let Some(range) = yaml_range(&n.edit.text, frontmatter::end(n.nodes())) else {
        return;
    };
    let yaml = n.edit.text[range].to_owned();
    let (fields, error) = match s.parser.properties(&yaml) {
        Ok(fields) => (fields, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    s.properties = Some(Panel {
        note,
        fields,
        yaml,
        error,
        editing: Editor::Overview,
    });
    tx.focus_when_shown("properties-yaml", false);
}

fn back(s: &mut State, tx: &mut Tx) {
    if let Some(panel) = &mut s.properties {
        panel.editing = Editor::Overview;
        panel.error = s.parser.properties(&panel.yaml).err();
    }
    tx.focus_when_shown("properties-yaml", false);
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.properties = None;
    s.focus_active(tx);
}

fn yaml_mode(s: &mut State, tx: &mut Tx) {
    if let Some(panel) = &mut s.properties {
        panel.editing = Editor::Yaml(TextEdit::new(&panel.yaml));
    }
    tx.focus_when_shown("properties-raw", false);
}

fn source(s: &mut State, tx: &mut Tx) {
    if let Some(panel) = s.properties.take() {
        let edit = &mut *s.notes[panel.note].edit;
        edit.set_caret(frontmatter::yaml_start(&edit.text));
    }
    s.focus_active(tx);
}

fn field(s: &mut State, at: Option<usize>, tx: &mut Tx) {
    let Some(panel) = &mut s.properties else {
        return;
    };
    let existing = at.map(|i| panel.fields[i].clone());
    if existing
        .as_ref()
        .is_some_and(|(_, kind, _)| !matches!(kind.as_str(), "text" | "number" | "boolean"))
    {
        yaml_mode(s, tx);
        return;
    }
    let (key, kind, contents) = existing
        .clone()
        .unwrap_or_else(|| (String::new(), "text".into(), String::new()));
    let mut value = TextEdit::new(contents);
    value.set_selection(0, value.text.len());
    panel.editing = Editor::Field {
        existing: existing.map(|(name, _, _)| name),
        name: TextEdit::new(key),
        value: Box::new(value),
        kind,
        choosing: SelectState::default(),
    };
    panel.error = None;
    tx.focus_when_shown(
        if at.is_none() {
            "properties-name"
        } else {
            "properties-value"
        },
        false,
    );
}

fn apply(s: &mut State, tx: &mut Tx) {
    let Some(panel) = &mut s.properties else {
        return;
    };
    let note = &mut s.notes[panel.note];
    let Some(range) = yaml_range(&note.edit.text, frontmatter::end(note.nodes()))
        .filter(|range| &note.edit.text[range.clone()] == panel.yaml.as_str())
    else {
        panel.error = Some("The note’s properties changed. Reopen the editor to load them.".into());
        return;
    };
    let updated = match &panel.editing {
        Editor::Overview => return,
        Editor::Yaml(value) => s
            .parser
            .validate_properties(&value.text)
            .map(|()| value.text.clone()),
        Editor::Field {
            existing,
            name,
            kind,
            value,
            ..
        } => {
            let key = existing.as_deref().unwrap_or(name.text.trim());
            if key.is_empty() {
                panel.error = Some("Enter a property name.".into());
                return;
            }
            s.parser
                .update_property(&panel.yaml, key, kind, &value.text, existing.is_none())
        }
    };
    let mut updated = match updated {
        Ok(value) => value,
        Err(error) => {
            panel.error = Some(error);
            return;
        }
    };
    let opening = &note.edit.text[..range.start];
    let eol = if opening.ends_with("\r\n") {
        "\r\n"
    } else if opening.ends_with('\r') {
        "\r"
    } else {
        "\n"
    };
    updated = updated
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', eol);
    if updated.trim().is_empty() {
        updated = format!("{{}}{eol}");
    } else if !updated.ends_with(eol) {
        updated.push_str(eol);
    }
    // A raw YAML editor may have inserted a second document or a top-level delimiter.
    // Ensure exactly this prefix still parses as one properties block before replacing it.
    let prefix = format!(
        "{opening}{updated}{}",
        &note.edit.text[range.end..frontmatter::end(note.nodes())]
    );
    let expected = prefix.len();
    if !s
        .parser
        .parse(&prefix)
        .is_ok_and(|nodes| frontmatter::end(&nodes) == expected)
    {
        panel.error = Some("Enter one YAML mapping without surrounding separators.".into());
        return;
    }
    let index = panel.note;
    if updated != panel.yaml {
        let caret = if note.edit.focus >= range.end {
            range.start + updated.len() + note.edit.focus - range.end
        } else {
            prefix.len()
        };
        editing::replace(&mut note.edit, range, &updated);
        note.edit.set_caret(caret);
        s.edited(index, tx);
    }
    dismiss(s, tx);
}

fn overview(panel: &Panel, kit: &Kit) -> El {
    let mut list = col().max_h(280.0).scroll(ScrollSpec::default());
    for (i, (name, kind, value)) in panel.fields.iter().enumerate() {
        let display = if value.is_empty() {
            kind.clone()
        } else {
            value.clone()
        };
        list = list.child(
            SidebarRow::new(name)
                .subtitle(display)
                .on_select(move |s: &mut State, tx| field(s, Some(i), tx))
                .build(kit)
                .key(format!("property-{i}")),
        );
    }
    if panel.fields.is_empty() && panel.error.is_none() {
        list = list.child(text("No properties yet.").font(UI));
    }
    col().gap(metrics::SPACE_3).child(list).child(
        row()
            .gap(metrics::SPACE_2)
            .child(
                Button::new("Edit source")
                    .on_press(source)
                    .build(kit)
                    .key("properties-source"),
            )
            .child(spacer())
            .child(
                Button::new("Edit YAML")
                    .on_press(yaml_mode)
                    .build(kit)
                    .key("properties-yaml"),
            )
            .child(
                Button::new("Add property")
                    .disabled(panel.error.is_some())
                    .on_press(|s: &mut State, tx: &mut Tx| field(s, None, tx))
                    .build(kit)
                    .key("properties-add"),
            ),
    )
}

fn select_type(kind: &str, choosing: &SelectState, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let select = Select::options(
        "properties-type",
        TYPES.map(|(id, label)| SelectOption::new(id, label)),
    )
    .label("Type")
    .appearance(SelectAppearance::Field)
    .current(Some(kind))
    .open_state(choosing, |s: &mut State| {
        let Some(Panel {
            editing: Editor::Field { choosing, .. },
            ..
        }) = &mut s.properties
        else {
            unreachable!()
        };
        choosing
    })
    .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
        if let Some(Panel {
            editing: Editor::Field { kind, value, .. },
            ..
        }) = &mut s.properties
        {
            *kind = id.into();
            value.replace_text(if id == "boolean" { "false" } else { "" });
        }
    });
    crate::ui::select(select, kit, overlays)
}

fn buttons(label: &str, kit: &Kit) -> El {
    row()
        .justify_end()
        .gap(metrics::SPACE_2)
        .child(Button::new("Back").on_press(back).build(kit))
        .child(
            Button::new(label)
                .variant(ButtonVariant::Submit)
                .on_press(apply)
                .build(kit)
                .key("properties-apply"),
        )
}

pub fn overlay(s: &State, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(panel) = &s.properties else { return };
    let error = panel
        .error
        .as_ref()
        .map(|err| text(err.clone()).font(UI).wrap().role("alert"));
    let mut menus = Vec::new();
    let title;
    let body = match &panel.editing {
        Editor::Overview => {
            title = "Properties";
            overview(panel, kit)
        }
        Editor::Yaml(yaml) => {
            title = "Edit YAML";
            col()
                .gap(metrics::SPACE_3)
                .child(
                    TextArea::new(yaml)
                        .label("YAML")
                        .rows(10)
                        .return_inserts_newline(true)
                        .on_edit(|s: &mut State| {
                            match &mut s.properties.as_mut().unwrap().editing {
                                Editor::Yaml(edit) => edit,
                                _ => unreachable!(),
                            }
                        })
                        .build(kit)
                        .key("properties-raw"),
                )
                .child(buttons("Apply YAML", kit))
        }
        Editor::Field {
            existing,
            name,
            value,
            kind,
            choosing,
        } => {
            title = if existing.is_some() {
                "Edit property"
            } else {
                "Add property"
            };
            let name = if let Some(name) = existing {
                text(name.clone()).font(UI)
            } else {
                TextInput::new(name)
                    .label("Property name")
                    .width(None)
                    .on_edit(
                        |s: &mut State| match &mut s.properties.as_mut().unwrap().editing {
                            Editor::Field { name, .. } => name,
                            _ => unreachable!(),
                        },
                    )
                    .build(kit)
                    .key("properties-name")
            };
            let value_field = match kind.as_str() {
                "boolean" => Some(
                    Button::new(if value.text == "true" {
                        "True"
                    } else {
                        "False"
                    })
                    .on_press(|s: &mut State, _: &mut Tx| {
                        if let Some(Panel {
                            editing: Editor::Field { value, .. },
                            ..
                        }) = &mut s.properties
                        {
                            value.replace_text(if value.text == "true" {
                                "false"
                            } else {
                                "true"
                            });
                        }
                    })
                    .build(kit)
                    .key("properties-value"),
                ),
                "list" | "object" => None,
                _ => Some(
                    TextInput::new(value)
                        .label("Value")
                        .width(None)
                        .on_edit(|s: &mut State| {
                            match &mut s.properties.as_mut().unwrap().editing {
                                Editor::Field { value, .. } => value,
                                _ => unreachable!(),
                            }
                        })
                        .on_submit(apply)
                        .build(kit)
                        .key("properties-value"),
                ),
            };
            col()
                .gap(metrics::SPACE_3)
                .child(name)
                .children(
                    existing
                        .is_none()
                        .then(|| select_type(kind, choosing, kit, &mut menus)),
                )
                .children(value_field)
                .child(buttons("Apply", kit))
        }
    };
    Dialog::new("properties", title)
        .open(true)
        .width(490.0)
        .fit()
        .on_close_tx(dismiss)
        .child(
            col()
                .padding(metrics::SPACE_4)
                .gap(metrics::SPACE_3)
                .children(error)
                .child(body),
        )
        .build(kit, overlays);
    overlays.extend(menus);
}

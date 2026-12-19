use hibi_doc::{Edit, EditError, LineBreak, SourceStore};
use serde_json::{Value, json};

const VECTORS: &str = include_str!("../../../tools/vectors/doc/source-buffer-oracle.json");

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|value| number(value).try_into().unwrap())
        .collect()
}

fn edits(value: &Value) -> Vec<Edit> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|row| Edit {
            range: number(&row[0])..number(&row[1]),
            insert: units(&row[2]),
        })
        .collect()
}

#[test]
fn typescript_coordinates_and_encoding() {
    let vectors: Value = serde_json::from_str(VECTORS).unwrap();
    for case in vectors["sources"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut raw = Vec::new();
        for part in case["input"].as_array().unwrap() {
            if part.is_array() {
                raw.extend(units(part));
            } else {
                raw.extend(std::iter::repeat_n::<u16>(
                    number(&part["unit"]).try_into().unwrap(),
                    number(&part["repeat"]),
                ));
            }
        }
        let snapshot = SourceStore::from_utf16(&raw).snapshot();
        assert_eq!(snapshot.to_utf16(), raw, "{name}");
        let m = snapshot.metrics();
        let first = m.first_unit.map_or(-1, i32::from);
        let last = m.last_unit.map_or(-1, i32::from);
        assert_eq!(
            json!({
                "rawUnits": m.raw_units,
                "normalizedUnits": m.normalized_units,
                "utf8Bytes": m.utf8_bytes,
                "breaks": m.breaks,
                "nonWhitespaceUnits": m.non_whitespace_units,
                "firstUnit": first,
                "lastUnit": last,
            }),
            case["metrics"],
            "{name}",
        );
        let line_break = match case["lineBreak"].as_str().unwrap() {
            "\n" => LineBreak::Lf,
            "\r" => LineBreak::Cr,
            "\r\n" => LineBreak::CrLf,
            other => panic!("unexpected line ending {other:?}"),
        };
        assert_eq!(snapshot.preferred_line_break(), line_break, "{name}");
        let line_starts: Vec<_> = (1..=snapshot.line_count())
            .map(|line| snapshot.line_start(line))
            .collect();
        assert_eq!(json!(line_starts), case["lineStarts"], "{name}");
        for row in case["raw"].as_array().unwrap() {
            let at = number(&row[0]);
            let line = snapshot
                .line_at(at)
                .map(|line| [line.number, line.from, line.to]);
            assert_eq!(
                json!([
                    at,
                    snapshot.raw_to_editor(at),
                    snapshot.raw_to_byte(at),
                    snapshot.is_edit_boundary(at),
                    line,
                    snapshot.is_whitespace(at..snapshot.utf16_len()).unwrap(),
                ]),
                *row,
                "{name}, raw {at}",
            );
        }
        for row in case["editor"].as_array().unwrap() {
            assert_eq!(
                json!(snapshot.editor_to_raw(number(&row[0]))),
                row[1],
                "{name}, editor {}",
                row[0]
            );
        }
        for row in case["bytes"].as_array().unwrap() {
            assert_eq!(
                json!(snapshot.byte_to_raw(number(&row[0]))),
                row[1],
                "{name}, byte {}",
                row[0]
            );
        }
        if let Some(encoded) = case.get("encoded") {
            assert_eq!(
                json!(snapshot.to_utf8_lossy().as_bytes()),
                *encoded,
                "{name}"
            );
            assert_eq!(
                snapshot.normalized_utf16(),
                units(&case["normalized"]),
                "{name}"
            );
        } else {
            assert_eq!(
                snapshot.to_utf8_lossy(),
                String::from_utf16_lossy(&raw),
                "{name}"
            );
        }
    }
}

#[test]
fn typescript_projection_and_atomic_history() {
    let vectors: Value = serde_json::from_str(VECTORS).unwrap();
    for case in vectors["transactions"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let source = units(&case["source"]);
        let mut store = SourceStore::from_utf16(&source);
        let before = store.snapshot();
        let raw = edits(&case["raw"]);
        if let Some(input) = case.get("editorInput") {
            let mapped = before
                .source_changes_from_editor(&edits(input), before.preferred_line_break())
                .unwrap();
            assert_eq!(mapped, raw, "{name}");
        }
        let projected = before.editor_changes_from_source(&raw).unwrap();
        assert_eq!(projected, edits(&case["projected"]), "{name}");
        let mut normalized = before.normalized_utf16();
        for edit in projected.into_iter().rev() {
            normalized.splice(edit.range, edit.insert);
        }
        let prepared = store.prepare(&before, &raw).unwrap();
        assert_eq!(prepared.after().to_utf16(), units(&case["after"]), "{name}");
        let after = store.commit(prepared).unwrap();
        assert_eq!(after.normalized_utf16(), normalized, "{name}");
        assert_eq!(after.version(), 1, "{name}");
        assert_eq!(before.to_utf16(), source, "{name}");
        let undone = store.undo().unwrap().unwrap();
        assert_eq!(undone.to_utf16(), source, "{name}");
        assert_eq!(undone.version(), 2, "{name}");
        let redone = store.redo().unwrap().unwrap();
        assert_eq!(redone.to_utf16(), units(&case["after"]), "{name}");
        assert_eq!(redone.version(), 3, "{name}");
    }
}

#[test]
fn rejection_keeps_the_current_snapshot_and_history() {
    let mut store = SourceStore::new("a😀\r\nxyz");
    let before = store.snapshot();
    for (batch, error) in [
        (
            vec![Edit::new(0..1, "b"), Edit::new(999..1000, "q")],
            EditError::InvalidRange,
        ),
        (vec![Edit::new(2..2, "x")], EditError::InvalidRange),
        (vec![Edit::new(4..4, "x")], EditError::InvalidRange),
        (
            vec![Edit {
                range: 0..0,
                insert: vec![0xd800],
            }],
            EditError::InvalidUnicode,
        ),
        (
            vec![Edit::new(0..1, "x"), Edit::new(1..1, "y")],
            EditError::UnorderedRanges,
        ),
        (vec![Edit::new(0..1, "a")], EditError::NoChange),
    ] {
        assert_eq!(store.edit(&before, &batch).unwrap_err(), error);
        assert!(store.undo().unwrap().is_none());
    }
    let good = [Edit::new(0..1, "b")];
    let stale = store.prepare(&before, &good).unwrap();
    let foreign = SourceStore::new("a😀\r\nxyz").snapshot();
    assert_eq!(
        store.prepare(&foreign, &good).unwrap_err(),
        EditError::Stale
    );
    assert_eq!(store.edit(&before, &good).unwrap().version(), 1);
    assert_eq!(store.commit(stale).unwrap_err(), EditError::Stale);
    let rolled_back = store.undo().unwrap().unwrap();
    assert_eq!(store.prepare(&before, &good).unwrap_err(), EditError::Stale);
    store.edit(&rolled_back, &[Edit::new(0..1, "c")]).unwrap();
    assert!(store.redo().unwrap().is_none());
}

#[test]
fn edits_can_join_old_surrogates_and_undo_restores_the_exact_units() {
    let mut store = SourceStore::from_utf16(&[0xd83d, b'x' as u16, 0xde00]);
    let before = store.snapshot();
    let after = store.edit(&before, &[Edit::new(1..2, "")]).unwrap();
    assert_eq!(after.to_utf8_lossy(), "😀");
    assert_eq!(after.raw_to_byte(1), None);
    assert_eq!(store.undo().unwrap().unwrap().to_utf16(), before.to_utf16());
}

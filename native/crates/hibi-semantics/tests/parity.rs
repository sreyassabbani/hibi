use hibi_semantics::{OutlineLabel, OutlinePart, TextCount, count_text, outline_label};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vectors {
    counts: Vec<CountVector>,
    labels: Vec<LabelVector>,
}

#[derive(Deserialize)]
struct CountVector {
    name: String,
    text: String,
    expected: Count,
}

#[derive(Deserialize)]
struct Count {
    words: usize,
    characters: usize,
}

#[derive(Deserialize)]
struct LabelVector {
    name: String,
    parts: Vec<Part>,
    expected: Label,
}

#[derive(Deserialize)]
struct Label {
    label: String,
    parts: Option<Vec<Part>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Part {
    Text(String),
    Formula { latex: String },
}

impl From<Part> for OutlinePart {
    fn from(part: Part) -> Self {
        match part {
            Part::Text(text) => Self::Text(text),
            Part::Formula { latex } => Self::Latex(latex),
        }
    }
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("vectors.json")).unwrap()
}

#[test]
fn counts_match_hibi_text_segmentation() {
    for CountVector {
        name,
        text,
        expected,
    } in vectors().counts
    {
        assert_eq!(
            count_text(&text),
            TextCount {
                words: expected.words,
                characters: expected.characters
            },
            "{name}"
        );
    }
}

#[test]
fn outline_labels_match_hibi() {
    for LabelVector {
        name,
        parts,
        expected,
    } in vectors().labels
    {
        let parts: Vec<_> = parts.into_iter().map(OutlinePart::from).collect();
        assert_eq!(
            outline_label(&parts),
            OutlineLabel {
                label: expected.label,
                parts: expected
                    .parts
                    .map(|parts| parts.into_iter().map(OutlinePart::from).collect()),
            },
            "{name}"
        );
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OutlinePart {
    Text(String),
    Latex(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutlineLabel {
    pub label: String,
    pub parts: Option<Vec<OutlinePart>>,
}

/// Builds a one-line outline label from the visible text and formulas of an
/// already-parsed heading. Formula parts retain their original LaTeX for display.
pub fn outline_label(parts: &[OutlinePart]) -> OutlineLabel {
    let flat = collapse_whitespace(parts.iter().flat_map(|part| match part {
        OutlinePart::Text(text) | OutlinePart::Latex(text) => text.chars(),
    }));
    let text = flat.trim_matches(' ');
    let label = if text.is_empty() {
        "Untitled heading".to_owned()
    } else {
        text.to_owned()
    };

    if parts
        .iter()
        .all(|part| matches!(part, OutlinePart::Text(_)))
    {
        return OutlineLabel { label, parts: None };
    }

    // Fold adjacent text before collapsing whitespace. A formula, even an
    // empty one, ends the text run and preserves whitespace on either side.
    let mut joined = Vec::new();
    for part in parts {
        match (part, joined.last_mut()) {
            (OutlinePart::Text(text), Some(OutlinePart::Text(previous))) => {
                previous.push_str(text);
            }
            _ => joined.push(part.clone()),
        }
    }
    let last = joined.len() - 1;
    let parts = joined
        .into_iter()
        .enumerate()
        .filter_map(|(index, part)| match part {
            OutlinePart::Latex(_) => Some(part),
            OutlinePart::Text(text) => {
                let collapsed = collapse_whitespace(text.chars());
                let mut text = collapsed.as_str();
                if index == 0 {
                    text = text.trim_start_matches(' ');
                }
                if index == last {
                    text = text.trim_end_matches(' ');
                }
                (!text.is_empty()).then(|| OutlinePart::Text(text.to_owned()))
            }
        })
        .collect();
    OutlineLabel {
        label,
        parts: Some(parts),
    }
}

fn collapse_whitespace(chars: impl Iterator<Item = char>) -> String {
    let mut text = String::new();
    let mut previous_space = false;
    for ch in chars {
        // Match ECMAScript \s, including BOM and excluding NEXT LINE (U+0085).
        let space = matches!(
            ch,
            '\u{0009}'..='\u{000D}'
                | '\u{0020}'
                | '\u{00A0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
        );
        if !space {
            text.push(ch);
        } else if !previous_space {
            text.push(' ');
        }
        previous_space = space;
    }
    text
}

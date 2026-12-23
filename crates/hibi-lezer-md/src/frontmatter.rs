//! The YAML block that can start a note.

use std::cell::RefCell;

use saphyr_parser::{Event, Parser};

/// Longer front matter reads as Markdown.
const LIMIT: usize = 256 * 1024;

/// The text up to the end of the last front matter found.
#[derive(Default)]
pub struct Last(RefCell<String>);

impl Last {
    /// Where the front matter of `source` ends, or 0 without any.
    pub fn end(&self, source: &str) -> usize {
        let mut last = self.0.borrow_mut();
        if !last.is_empty()
            && source
                .strip_prefix(last.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\r', '\n']))
        {
            return last.len();
        }
        let end = end(source).unwrap_or(0);
        last.clear();
        last.push_str(&source[..end]);
        end
    }
}

fn end(source: &str) -> Option<usize> {
    let start = source.strip_prefix('\u{feff}').unwrap_or(source);
    let rest = start.strip_prefix("---")?.trim_start_matches([' ', '\t']);
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix(['\r', '\n']))?;
    let from = source.len() - rest.len();
    let mut at = from;
    loop {
        let line = &source[at..];
        let len = line.find(['\r', '\n']).unwrap_or(line.len());
        let text = line[..len].trim_end_matches([' ', '\t']);
        if text == "---" || text == "..." {
            let end = at + len;
            return (end < LIMIT && is_mapping(&source[from..at])).then_some(end);
        }
        if at + len == source.len() || at > LIMIT {
            return None;
        }
        at += len + 1;
    }
}

/// Whether `yaml` starts with a mapping. Mistakes later on don't matter, since the panel and
/// the editor show them.
fn is_mapping(yaml: &str) -> bool {
    Parser::new_from_str(yaml)
        .map_while(|event| event.ok())
        .map(|(event, _)| event)
        .find(|event| {
            !matches!(
                event,
                Event::StreamStart | Event::DocumentStart(_) | Event::Nothing
            )
        })
        .is_some_and(|event| matches!(event, Event::MappingStart(..)))
}

/// Whether the lines after the front matter read the same on their own. Lines end at `\n`, so
/// a lone `\r` leaves the closing fence on the same line as what follows.
pub fn splits(source: &str, end: usize) -> bool {
    let rest = &source[end..];
    rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")
}

/// Blanks out the front matter, so the rest keeps its place.
pub fn hide(source: &str, end: usize) -> String {
    let mut hidden: String = source[..end]
        .bytes()
        .map(|b| {
            if matches!(b, b'\r' | b'\n') {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    hidden.push_str(&source[end..]);
    hidden
}

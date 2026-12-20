//! Points links at the new path of a moved file, as Electron's `workspace-obsidian-links.ts`.
//!
//! Only the destination inside each link changes. Labels, aliases, headings, quoting and
//! everything around the links stay byte for byte, and code, math, HTML and comments are left
//! alone.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use hibi_lezer_md::Parser;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::links::{Paths, decode_percent};

pub type Edit = (Range<usize>, String);

/// The files before a move, and where the moved ones go.
pub struct Relink {
    paths: Paths,
    moves: HashMap<String, String>,
    next_paths: Vec<String>,
}

macro_rules! pattern {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a valid pattern"));
    };
}

pattern!(SCHEME, r"^(?i:[a-z][a-z0-9+.\-]*:|//)");
pattern!(ESCAPED, r"\\([\\()\[\]<> ])");
pattern!(PERCENT, r"(?i)%[0-9a-f]{2}");
pattern!(COMMENT, r"%%|<!--");
pattern!(YAML_LINK, r"\[\[([^\]\r\n]+)\]\]");
pattern!(
    FRONTMATTER,
    r"(?s)^\u{feff}?---[ \t]*(?:\r\n|\r|\n)(.*?)(?:\r\n|\r|\n)(?:---|\.\.\.)[ \t]*(?:\r|\n|$)"
);

/// Nodes whose text is never a link, however it looks.
const PROTECTED: [&str; 9] = [
    "FencedCode",
    "CodeBlock",
    "InlineCode",
    "InlineMath",
    "InlineMathLines",
    "BlockMath",
    "HTMLBlock",
    "CommentBlock",
    "HTMLTag",
];

fn fold(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

fn without_md(path: &str) -> &str {
    let split = path.len().saturating_sub(3);
    if path.is_char_boundary(split) && path[split..].eq_ignore_ascii_case(".md") {
        &path[..split]
    } else {
        path
    }
}

fn unescape(value: &str) -> String {
    ESCAPED.replace_all(value, "$1").into_owned()
}

/// `target` relative to the folder of the file `from`.
fn relative(from: &str, target: &str) -> String {
    let mut parent: Vec<&str> = from.split('/').collect();
    parent.pop();
    let parts: Vec<&str> = target.split('/').collect();
    let common = parent
        .iter()
        .zip(&parts)
        .take_while(|(a, b)| a == b)
        .count();
    std::iter::repeat_n("..", parent.len() - common)
        .chain(parts[common..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// Percent-encodes a path's components (`encodeObsidianPath`).
fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

impl Relink {
    /// `files` are all the files before the move, and `moves` maps each moved one to its new path.
    pub fn new(files: Vec<String>, moves: HashMap<String, String>) -> Self {
        let next_paths = files
            .iter()
            .map(|path| fold(moves.get(path).unwrap_or(path)))
            .collect();
        Self {
            paths: Paths::new(files),
            moves,
            next_paths,
        }
    }

    /// The shortest ending of `target` that names only it.
    fn shortest(&self, target: &str) -> String {
        let parts: Vec<&str> = target.split('/').collect();
        for count in 1..=parts.len() {
            let suffix = parts[parts.len() - count..].join("/");
            let key = fold(&suffix);
            let below = format!("/{key}");
            let matches = self
                .next_paths
                .iter()
                .filter(|path| **path == key || path.ends_with(&below));
            if matches.take(2).count() == 1 {
                return suffix;
            }
        }
        format!("/{target}")
    }

    fn resolve<'a>(&'a self, from: &'a str, value: &str, wiki: bool) -> Option<&'a str> {
        if wiki {
            return self.paths.wiki(from, value);
        }
        let literal = unescape(value);
        self.paths
            .local(from, &literal)
            .or_else(|| self.paths.wiki(from, &decode_percent(&literal)?))
    }

    /// What the destination `file`, written in the note at `from`, says after the move. `None`
    /// leaves it as it is.
    fn destination(&self, from: &str, file: &str, wiki: bool, angle: bool) -> Option<String> {
        if file.is_empty() || SCHEME.is_match(file) {
            return None;
        }
        let target = self.resolve(from, file, wiki)?;
        let moved = self.moves.get(target).map_or(target, String::as_str);
        let next_from = self.moves.get(from).map_or(from, String::as_str);
        if moved == target && next_from == from {
            return None;
        }
        let relative_style = file.starts_with('.')
            || (!file.starts_with('/')
                && if wiki {
                    file.contains('/')
                        && self.paths.wiki(from, &format!("./{file}")) == Some(target)
                } else {
                    self.paths.local(from, file) == Some(target)
                });
        let mut name = if file.starts_with('/') {
            format!("/{moved}")
        } else if relative_style {
            relative(next_from, moved)
        } else {
            self.shortest(moved)
        };
        if file.starts_with("./") && !name.starts_with('.') {
            name = format!("./{name}");
        }
        if wiki && !relative_style && file.contains('/') && !file.starts_with('/') {
            name = if fold(without_md(file)) == fold(without_md(target)) {
                moved.to_owned()
            } else {
                self.shortest(moved)
            };
        }
        if !file.to_lowercase().ends_with(".md") && name.to_lowercase().ends_with(".md") {
            name.truncate(name.len() - 3);
        }
        if wiki {
            return (name != file).then_some(name);
        }
        let literal = unescape(file);
        let literal = decode_percent(&literal).unwrap_or(literal);
        if name == literal {
            return None;
        }
        let written = if PERCENT.is_match(file) {
            // Keep characters outside ASCII readable if the link wrote them that way.
            if file.is_ascii() {
                encode(&name)
            } else {
                name.chars()
                    .map(|ch| {
                        if ch.is_ascii() {
                            encode(ch.encode_utf8(&mut [0; 4]))
                        } else {
                            ch.to_string()
                        }
                    })
                    .collect()
            }
        } else if angle {
            name.chars()
                .map(|ch| match ch {
                    '%' | '<' | '>' | '#' | '?' => encode(ch.encode_utf8(&mut [0; 4])),
                    _ => ch.to_string(),
                })
                .collect()
        } else {
            let backslashes = ESCAPED.is_match(file);
            name.chars()
                .map(|ch| match ch {
                    '\\' | '(' | ')' | '[' | ']' | '<' | '>' | ' ' if backslashes => {
                        format!("\\{ch}")
                    }
                    '\\' | '(' | ')' | '[' | ']' | ' ' | '<' | '>' | '#' | '?' | '%' => {
                        encode(ch.encode_utf8(&mut [0; 4]))
                    }
                    _ => ch.to_string(),
                })
                .collect()
        };
        (written != file).then_some(written)
    }

    /// The edits that update the links of the Markdown `source` of the note at `from`, in order.
    pub fn markdown(&self, parser: &Parser, source: &str, from: &str) -> Result<Vec<Edit>, String> {
        let nodes = parser.parse(source).map_err(|err| err.to_string())?;
        let frontmatter = FRONTMATTER.captures(source);
        let mut protected: Vec<Range<usize>> = Vec::new();
        if let Some(found) = &frontmatter {
            protected.push(0..found.get(0).expect("the match").end());
        }
        let (mut urls, mut wikis, mut links) = (Vec::new(), Vec::new(), Vec::new());
        // The enclosing nodes of the one being read.
        let mut open: Vec<(&str, usize)> = Vec::new();
        for node in &nodes {
            while open.last().is_some_and(|&(_, end)| node.from >= end) {
                open.pop();
            }
            let parent = open.last().map(|&(kind, _)| kind);
            open.push((node.kind, node.to));
            let span = node.from..node.to;
            match node.kind {
                "WikiTarget" => wikis.push(span),
                "Link" | "Image" | "LinkReference" => links.push(span),
                "URL" if matches!(parent, Some("Link" | "Image" | "LinkReference")) => {
                    urls.push(span);
                }
                kind if PROTECTED.contains(&kind) => protected.push(span),
                _ => {}
            }
        }
        let overlaps = |protected: &[Range<usize>], span: &Range<usize>| {
            protected
                .iter()
                .any(|range| span.start < range.end && span.end > range.start)
        };
        for comment in COMMENT.find_iter(source) {
            let escaped = source[..comment.start()]
                .bytes()
                .rev()
                .take_while(|&byte| byte == b'\\')
                .count()
                % 2
                == 1;
            if escaped || overlaps(&protected, &comment.range()) {
                continue;
            }
            let close = if comment.as_str() == "%%" {
                "%%"
            } else {
                "-->"
            };
            let end = source[comment.end()..]
                .find(close)
                .map_or(source.len(), |at| comment.end() + at + close.len());
            protected.push(comment.start()..end);
        }

        let mut edits = Vec::new();
        let mut replace = |span: &Range<usize>, wiki: bool| {
            if overlaps(&protected, span) {
                return;
            }
            let Range { mut start, mut end } = span.clone();
            let bytes = source.as_bytes();
            let angle = !wiki && bytes[start..end].first() == Some(&b'<') && bytes[end - 1] == b'>';
            if angle {
                start += 1;
                end -= 1;
            }
            // The grammar leaves a table's escape on the target side of `\|`.
            if wiki && end > start && bytes[end - 1] == b'\\' && bytes.get(end) == Some(&b'|') {
                end -= 1;
            }
            let raw = &source[start..end];
            let leading = raw.len() - raw.trim_start().len();
            let value = raw.trim();
            let stops: [char; 2] = if wiki { ['#', '|'] } else { ['?', '#'] };
            let file = value.find(stops).map_or(value, |at| &value[..at]).trim_end();
            if let Some(insert) = self.destination(from, file, wiki, angle) {
                let at = start + leading;
                edits.push((at..at + file.len(), insert));
            }
        };
        for span in &urls {
            replace(span, false);
        }
        for span in &wikis {
            let inside = links
                .iter()
                .any(|link| span.start >= link.start && span.end <= link.end);
            if !inside {
                replace(span, true);
            }
        }
        if let Some(found) = &frontmatter {
            let yaml = found.get(1).expect("the properties");
            // Only a valid mapping has strings to rewrite.
            if parser.validate_properties(yaml.as_str()).is_ok() {
                self.properties(yaml.as_str(), yaml.start(), from, &mut edits);
            }
        }
        edits.sort_by_key(|(range, _)| range.start);
        Ok(edits)
    }

    /// Wikilinks inside the string values of front matter.
    fn properties(&self, yaml: &str, offset: usize, from: &str, edits: &mut Vec<Edit>) {
        for (range, quote) in yaml_strings(yaml) {
            for link in YAML_LINK.captures_iter(&yaml[range.clone()]) {
                let value = link.get(1).expect("the link's inside");
                let inner = value.as_str();
                let mut file = inner.find(['#', '|']).map_or(inner, |at| &inner[..at]);
                if file.ends_with('\\') && inner[file.len()..].starts_with('|') {
                    file = &file[..file.len() - 1];
                }
                let leading = file.len() - file.trim_start().len();
                let name = file.trim();
                let decoded = match quote {
                    Quote::Single => name.replace("''", "'"),
                    Quote::Double => {
                        match serde_json::from_str::<String>(&format!("\"{name}\"")) {
                            Ok(decoded) => decoded,
                            Err(_) => continue,
                        }
                    }
                    Quote::None => name.to_owned(),
                };
                let Some(next) = self.destination(from, &decoded, true, false) else {
                    continue;
                };
                let insert = match quote {
                    Quote::Single => next.replace('\'', "''"),
                    Quote::Double => {
                        let quoted = serde_json::Value::String(next).to_string();
                        quoted[1..quoted.len() - 1].to_owned()
                    }
                    Quote::None => next,
                };
                let at = offset + range.start + value.start() + leading;
                edits.push((at..at + name.len(), insert));
            }
        }
    }

    /// The edits for an Obsidian canvas: the `file` of file cards and the links of text cards.
    /// JSON spacing, keys and unknown fields stay exact.
    pub fn canvas(&self, parser: &Parser, source: &str, from: &str) -> Result<Vec<Edit>, String> {
        let bom = if source.starts_with('\u{feff}') { 3 } else { 0 };
        let json = &source[bom..];
        let document: serde_json::Value = serde_json::from_str(json)
            .map_err(|_| format!("The canvas is not valid JSON: {from}"))?;
        let Some(nodes) = document.get("nodes").and_then(|nodes| nodes.as_array()) else {
            return Ok(Vec::new());
        };
        let spans = card_strings(json);
        let mut edits = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            let field = match node.get("type").and_then(|kind| kind.as_str()) {
                Some("file") => "file",
                Some("text") => "text",
                _ => continue,
            };
            let (Some(value), Some(span)) = (
                node.get(field).and_then(|value| value.as_str()),
                spans.get(&(i, field)),
            ) else {
                continue;
            };
            let next = if field == "file" {
                self.moves.get(value).cloned()
            } else {
                let links = self.markdown(parser, value, from)?;
                (!links.is_empty()).then(|| apply(value, &links))
            };
            if let Some(next) = next.filter(|next| next != value) {
                let written = serde_json::Value::String(next).to_string();
                edits.push((bom + span.start..bom + span.end, written));
            }
        }
        edits.sort_by_key(|(range, _)| range.start);
        Ok(edits)
    }
}

/// `source` with `edits`, which are in order and don't overlap.
pub fn apply(source: &str, edits: &[Edit]) -> String {
    let mut out = source.to_owned();
    for (range, insert) in edits.iter().rev() {
        out.replace_range(range.clone(), insert);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// The string values of a valid YAML mapping, with their quotes. Keys, comments and unquoted
/// `[[…]]`, which YAML reads as lists, are not among them.
fn yaml_strings(yaml: &str) -> Vec<(Range<usize>, Quote)> {
    let bytes = yaml.as_bytes();
    let line_end = |at: usize| {
        yaml[at..]
            .find(['\n', '\r'])
            .map_or(yaml.len(), |end| at + end)
    };
    let space = |at: usize| bytes.get(at).is_none_or(u8::is_ascii_whitespace);
    let is_key = |mut at: usize| {
        while bytes.get(at).is_some_and(|&b| b == b' ' || b == b'\t') {
            at += 1;
        }
        bytes.get(at) == Some(&b':')
    };
    let mut found = Vec::new();
    let (mut at, mut flow) = (0, 0usize);
    while at < bytes.len() {
        match bytes[at] {
            b if b.is_ascii_whitespace() => at += 1,
            b'#' if at == 0 || bytes[at - 1].is_ascii_whitespace() => at = line_end(at),
            quote @ (b'"' | b'\'') => {
                let mut end = at + 1;
                while end < bytes.len() {
                    if quote == b'"' && bytes[end] == b'\\' {
                        end += 2;
                        continue;
                    }
                    if bytes[end] == quote {
                        if quote == b'\'' && bytes.get(end + 1) == Some(&b'\'') {
                            end += 2;
                            continue;
                        }
                        break;
                    }
                    end += 1;
                }
                let end = (end + 1).min(bytes.len());
                if !is_key(end) {
                    let quote = if quote == b'"' {
                        Quote::Double
                    } else {
                        Quote::Single
                    };
                    found.push((at..end, quote));
                }
                at = end;
            }
            b'[' | b'{' => {
                flow += 1;
                at += 1;
            }
            b']' | b'}' => {
                flow = flow.saturating_sub(1);
                at += 1;
            }
            b',' => at += 1,
            b'-' | b':' | b'?' if space(at + 1) => at += 1,
            b':' if flow > 0 => at += 1,
            b'&' | b'*' | b'!' => {
                while !space(at) && !(flow > 0 && matches!(bytes[at], b',' | b']' | b'}')) {
                    at += 1;
                }
            }
            b'|' | b'>' if flow == 0 => {
                // A block of text: every following line indented past this one.
                let line = yaml[..at].rfind(['\n', '\r']).map_or(0, |i| i + 1);
                let indent = |line: usize| yaml[line..].bytes().take_while(|&b| b == b' ').count();
                let own = indent(line);
                let mut next = line_end(at);
                let start = next;
                while next < bytes.len() {
                    let from = next + 1;
                    let end = line_end(from.min(bytes.len()));
                    if !yaml[from.min(end)..end].trim().is_empty() && indent(from) <= own {
                        break;
                    }
                    next = end.max(from);
                }
                let end = next.min(bytes.len());
                found.push((start..end, Quote::None));
                at = end;
            }
            _ => {
                let start = at;
                let stop = line_end(at);
                let mut key = false;
                while at < stop {
                    match bytes[at] {
                        b'#' if bytes[at - 1].is_ascii_whitespace() => break,
                        b':' if space(at + 1) => {
                            key = true;
                            break;
                        }
                        b',' | b'[' | b']' | b'{' | b'}' if flow > 0 => break,
                        _ => at += 1,
                    }
                }
                if !key {
                    found.push((start..at, Quote::None));
                }
            }
        }
    }
    found
}

/// Where the `file` and `text` strings of each card sit in valid canvas JSON.
fn card_strings(json: &str) -> HashMap<(usize, &'static str), Range<usize>> {
    enum Frame {
        Object(Option<String>),
        Array(usize),
    }
    let bytes = json.as_bytes();
    let mut stack: Vec<Frame> = Vec::new();
    let mut found = HashMap::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'{' => stack.push(Frame::Object(None)),
            b'[' => stack.push(Frame::Array(0)),
            b'}' | b']' => {
                stack.pop();
            }
            b',' => match stack.last_mut() {
                Some(Frame::Object(key)) => *key = None,
                Some(Frame::Array(index)) => *index += 1,
                None => {}
            },
            b'"' => {
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let span = at..(end + 1).min(bytes.len());
                at = span.end;
                match stack.as_mut_slice() {
                    [.., Frame::Object(key @ None)] => {
                        *key = serde_json::from_str(&json[span]).ok();
                    }
                    [
                        Frame::Object(Some(top)),
                        Frame::Array(index),
                        Frame::Object(Some(field)),
                    ] if top == "nodes" => {
                        let field = match field.as_str() {
                            "file" => "file",
                            "text" => "text",
                            _ => continue,
                        };
                        found.insert((*index, field), span);
                    }
                    _ => {}
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rewrites `source`, written in `from`, after `moves`, over the files of `vault`.
    fn rewrite(vault: &[&str], moves: &[(&str, &str)], from: &str, source: &str) -> String {
        let relink = Relink::new(
            vault.iter().map(|&path| path.to_owned()).collect(),
            moves
                .iter()
                .map(|&(a, b)| (a.to_owned(), b.to_owned()))
                .collect(),
        );
        let parser = Parser::new().unwrap();
        apply(source, &relink.markdown(&parser, source, from).unwrap())
    }

    const VAULT: [&str; 6] = [
        "Index.md",
        "notes/Plan.md",
        "notes/Garden.md",
        "archive/Old.md",
        "assets/leaf.png",
        "Café.md",
    ];

    fn renamed(source: &str) -> String {
        rewrite(
            &VAULT,
            &[("notes/Plan.md", "notes/Road map.md")],
            "Index.md",
            source,
        )
    }

    #[test]
    fn wikilinks_keep_their_aliases_headings_and_style() {
        for (before, after) in [
            ("[[Plan]]", "[[Road map]]"),
            ("[[Plan|the plan]]", "[[Road map|the plan]]"),
            ("[[Plan#Next]]", "[[Road map#Next]]"),
            ("[[Plan#^block|x]]", "[[Road map#^block|x]]"),
            ("![[Plan]]", "![[Road map]]"),
            ("[[ Plan |x]]", "[[ Road map |x]]"),
            ("[[notes/Plan]]", "[[notes/Road map]]"),
            ("[[Plan.md]]", "[[Road map.md]]"),
            ("| [[Plan\\|x]] |\n|---|\n", "| [[Road map\\|x]] |\n|---|\n"),
            ("[[Garden]] and [[Missing]]", "[[Garden]] and [[Missing]]"),
        ] {
            assert_eq!(renamed(before), after, "{before}");
        }
    }

    #[test]
    fn markdown_links_keep_their_encoding_and_relative_form() {
        for (before, after) in [
            ("[a](notes/Plan.md)", "[a](notes/Road%20map.md)"),
            ("[a](notes/Plan.md#next)", "[a](notes/Road%20map.md#next)"),
            ("[a](./notes/Plan.md)", "[a](./notes/Road%20map.md)"),
            ("[a](<notes/Plan.md>)", "[a](<notes/Road map.md>)"),
            ("![a](notes/Plan)", "![a](notes/Road%20map)"),
            ("[a]: notes/Plan.md \"t\"", "[a]: notes/Road%20map.md \"t\""),
            ("[a](notes/Pl%61n.md)", "[a](notes/Road%20map.md)"),
            (
                "[a](https://example.org/notes/Plan.md)",
                "[a](https://example.org/notes/Plan.md)",
            ),
            ("[a](#Plan)", "[a](#Plan)"),
        ] {
            assert_eq!(renamed(before), after, "{before}");
        }
        assert_eq!(
            rewrite(
                &VAULT,
                &[("Café.md", "Thé vert.md")],
                "Index.md",
                "[a](Caf%C3%A9.md) [b](Café.md) [c](Café%2Emd)",
            ),
            // An encoded extension doesn't count as one, so it is dropped, as in Electron.
            "[a](Th%C3%A9%20vert.md) [b](Thé%20vert.md) [c](Thé%20vert)"
        );
    }

    #[test]
    fn a_moved_note_keeps_its_own_links_pointing_where_they_did() {
        let moves = [("notes/Plan.md", "archive/deep/Plan.md")];
        let source = "[g](Garden.md) [o](../archive/Old.md) ![l](../assets/leaf.png) [[Garden]]";
        assert_eq!(
            rewrite(&VAULT, &moves, "notes/Plan.md", source),
            "[g](../../notes/Garden.md) [o](../Old.md) ![l](../../assets/leaf.png) [[Garden]]"
        );
        // A folder moved as a whole keeps the links among its own files.
        let folder = [
            ("notes/Plan.md", "garden/Plan.md"),
            ("notes/Garden.md", "garden/Garden.md"),
        ];
        assert_eq!(
            rewrite(&VAULT, &folder, "notes/Plan.md", "[g](Garden.md)"),
            "[g](Garden.md)"
        );
        assert_eq!(
            rewrite(&VAULT, &folder, "Index.md", "[g](notes/Garden.md)"),
            "[g](garden/Garden.md)"
        );
    }

    #[test]
    fn an_ambiguous_new_name_gets_enough_of_its_path() {
        let moves = [("notes/Plan.md", "notes/Old.md")];
        assert_eq!(
            rewrite(&VAULT, &moves, "Index.md", "[[Plan]]"),
            "[[notes/Old]]"
        );
    }

    #[test]
    fn code_math_html_and_comments_are_left_alone() {
        for source in [
            "`[[Plan]]`",
            "```md\n[[Plan]] [a](notes/Plan.md)\n```",
            "    [a](notes/Plan.md)",
            "$[[Plan]]$",
            "$$\n[[Plan]]\n$$",
            "<div>\n[[Plan]]\n</div>",
            "<!-- [[Plan]] -->",
            "%% [[Plan]] %%",
            "text %%\n[[Plan]]\n%% more",
        ] {
            assert_eq!(renamed(source), source);
        }
        assert_eq!(renamed("\\%% [[Plan]]"), "\\%% [[Road map]]");
        assert_eq!(renamed("`%%` [[Plan]]"), "`%%` [[Road map]]");
    }

    #[test]
    fn front_matter_strings_are_updated_and_keys_and_comments_are_not() {
        let source = "---\n# [[Plan]]\nup: \"[[Plan|p]]\"\nrelated:\n  - '[[Plan]]'\n  - see [[Plan]] too\nflow: [\"[[Plan]]\", x]\nnested: [[Plan]]\n\"[[Plan]]\": key\nabout: |\n  Read [[Plan]].\nafter: 1\n---\n[[Plan]]\n";
        let expected = "---\n# [[Plan]]\nup: \"[[Road map|p]]\"\nrelated:\n  - '[[Road map]]'\n  - see [[Road map]] too\nflow: [\"[[Road map]]\", x]\nnested: [[Plan]]\n\"[[Plan]]\": key\nabout: |\n  Read [[Road map]].\nafter: 1\n---\n[[Road map]]\n";
        assert_eq!(renamed(source), expected);
        let broken = "---\nup: \"[[Plan]]\n---\n";
        assert_eq!(renamed(broken), broken);
    }

    #[test]
    fn line_endings_and_a_byte_order_mark_survive() {
        assert_eq!(
            renamed("\u{feff}# T\r\n\r\n[[Plan]]\r\n"),
            "\u{feff}# T\r\n\r\n[[Road map]]\r\n"
        );
    }

    #[test]
    fn canvas_cards_follow_and_the_rest_of_the_json_stays() {
        let relink = Relink::new(
            VAULT.iter().map(|&path| path.to_owned()).collect(),
            [("notes/Plan.md".to_owned(), "notes/Map.md".to_owned())].into(),
        );
        let parser = Parser::new().unwrap();
        let source = "{\n\t\"nodes\":[\n\t\t{\"id\":\"1\",\"type\":\"file\",\"file\":\"notes/Plan.md\",\"x\":1},\n\t\t{\"type\":\"text\",\"text\":\"See [[Plan]]\\nnow\",\"extra\":{\"file\":\"notes/Plan.md\"}}\n\t],\n\t\"edges\":[]\n}\n";
        let edits = relink.canvas(&parser, source, "Board.canvas").unwrap();
        assert_eq!(
            apply(source, &edits),
            source
                .replacen("\"notes/Plan.md\"", "\"notes/Map.md\"", 1)
                .replace("[[Plan]]", "[[Map]]")
        );
        assert!(relink.canvas(&parser, "nope", "Board.canvas").is_err());
    }
}

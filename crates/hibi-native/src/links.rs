//! Which workspace note a link points at.
//!
//! The editor's links and the backlinks index both resolve through [`Paths`], so a link that
//! opens a note is always the one counted as its backlink.

use std::collections::{HashMap, HashSet};

use unicode_normalization::UnicodeNormalization;

/// Resolve links with the same precedence as the Electron workspace reference index.
/// The basename index limits wiki fallback to files with the requested name.
#[derive(Default)]
pub struct Paths {
    pub files: HashSet<String>,
    /// Each file and its folded path, under its folded name.
    basenames: HashMap<String, Vec<(String, String)>>,
}

/// When following a link, only a genuine miss may offer to create a note.
#[derive(Debug, PartialEq, Eq)]
pub enum WikiError {
    Missing,
    Ambiguous,
    Invalid,
}

impl Paths {
    pub fn new(files: Vec<String>) -> Self {
        let mut basenames: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for file in &files {
            let key = fold(file);
            basenames
                .entry(basename(&key).to_owned())
                .or_default()
                .push((file.clone(), key));
        }
        Self {
            files: files.into_iter().collect(),
            basenames,
        }
    }

    fn exact(&self, path: &str) -> Option<&str> {
        self.files
            .get(path)
            .or_else(|| self.files.get(&format!("{path}.md")))
            .map(String::as_str)
    }

    /// The note a Markdown link's `href` opens from the note at `from`.
    pub fn local(&self, from: &str, href: &str) -> Option<&str> {
        self.exact(&local_path(from, href)?)
    }

    /// The note a `[[wikilink]]` opens from the note at `from`. A name that fits several notes
    /// equally well opens none, as in Electron.
    pub fn wiki<'a>(&'a self, from: &'a str, target: &str) -> Option<&'a str> {
        self.resolve_wiki(from, target).ok()
    }

    pub fn resolve_wiki<'a>(&'a self, from: &'a str, target: &str) -> Result<&'a str, WikiError> {
        let name = target.split('#').next().unwrap_or_default().trim();
        if name.is_empty() {
            return Ok(from);
        }
        if name.contains(['\\', '\0']) {
            return Err(WikiError::Invalid);
        }
        let relative = ["./", "../", "/"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        let name = if relative {
            local_path(from, name).ok_or(WikiError::Invalid)?
        } else {
            if name.split('/').any(|part| part == "..") {
                return Err(WikiError::Invalid);
            }
            name.to_owned()
        };
        let mut candidates = vec![name.as_str()];
        let markdown = format!("{name}.md");
        if relative || !name.to_ascii_lowercase().ends_with(".md") {
            candidates.push(&markdown);
        }
        let parent = from.rsplit_once('/').map_or("", |(parent, _)| parent);
        let beside = |candidate: &str| {
            (!relative && !parent.is_empty()).then(|| format!("{parent}/{candidate}"))
        };
        let locations: Vec<String> = candidates
            .iter()
            .flat_map(|candidate| std::iter::once((*candidate).to_owned()).chain(beside(candidate)))
            .collect();
        if let Some(exact) = locations.iter().find_map(|path| self.files.get(path)) {
            return Ok(exact);
        }

        let possible: Vec<_> = candidates
            .iter()
            .filter_map(|candidate| self.basenames.get(&fold(basename(candidate))))
            .flatten()
            .map(|(path, key)| (path.as_str(), key.as_str()))
            .collect();
        for location in locations {
            let key = fold(&location);
            let mut matches = possible
                .iter()
                .filter(|(_, folded)| *folded == key)
                .map(|(path, _)| *path);
            if let Some(first) = matches.next() {
                return matches
                    .next()
                    .is_none()
                    .then_some(first)
                    .ok_or(WikiError::Ambiguous);
            }
        }
        if relative {
            return Err(WikiError::Missing);
        }
        if name.contains('/') {
            let suffixes: Vec<_> = candidates
                .iter()
                .map(|path| format!("/{}", fold(path)))
                .collect();
            return unique(
                possible
                    .into_iter()
                    .filter(|(_, key)| suffixes.iter().any(|suffix| key.ends_with(suffix)))
                    .map(|(path, _)| path),
            );
        }
        let mut exact = possible
            .iter()
            .map(|(path, _)| *path)
            .filter(|path| candidates.contains(&basename(path)));
        if let Some(first) = exact.next() {
            return exact
                .next()
                .is_none()
                .then_some(first)
                .ok_or(WikiError::Ambiguous);
        }
        unique(possible.into_iter().map(|(path, _)| path))
    }
}

fn unique<'a>(mut paths: impl Iterator<Item = &'a str>) -> Result<&'a str, WikiError> {
    let first = paths.next().ok_or(WikiError::Missing)?;
    paths
        .next()
        .is_none()
        .then_some(first)
        .ok_or(WikiError::Ambiguous)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

pub(crate) fn fold(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    path.nfc().collect::<String>().to_lowercase()
}

pub fn local_path(from: &str, href: &str) -> Option<String> {
    let path = href.split(['?', '#']).next()?;
    if path.starts_with("//") || path.split('/').next()?.contains(':') {
        return None;
    }
    let path = decode_percent(path)?;
    if path.is_empty() || path.contains(['\\', '\0']) {
        return None;
    }
    let mut parts = Vec::new();
    if !path.starts_with('/')
        && let Some((parent, _)) = from.rsplit_once('/')
    {
        parts.extend(parent.split('/'));
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Undoes a URL's `%20`-style escapes, or `None` if they are malformed.
pub fn decode_percent(path: &str) -> Option<String> {
    let mut bytes = path.bytes();
    let mut decoded = Vec::with_capacity(path.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)? as u8;
            let low = char::from(bytes.next()?).to_digit(16)? as u8;
            decoded.push(high * 16 + low);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

/// Undoes Markdown's backslash escapes.
pub fn unescape(raw: &str) -> String {
    let mut chars = raw.chars().peekable();
    let mut out = String::with_capacity(raw.len());
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            out.extend(chars.next());
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_local_paths_and_disambiguates_wikilinks() {
        let paths = Paths::new(
            [
                "archive/Garden.md",
                "notes/Garden.md",
                "notes/Plan.md",
                "Café.md",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        );
        assert_eq!(
            paths.local("notes/Plan.md", "./Garden#soil"),
            Some("notes/Garden.md")
        );
        assert_eq!(
            paths.local("notes/Plan.md", "/Caf%C3%A9.md"),
            Some("Café.md")
        );
        for href in [
            "../../Café.md",
            "https://example.org/Café.md",
            "#soil",
            "/Caf%C3.md",
        ] {
            assert_eq!(paths.local("notes/Plan.md", href), None, "{href}");
        }
        assert_eq!(paths.wiki("Plan.md", "Garden"), None);
        assert_eq!(
            paths.wiki("notes/Plan.md", "Garden"),
            Some("notes/Garden.md")
        );
        assert_eq!(
            paths.wiki("notes/Plan.md", "../archive/garden#soil"),
            Some("archive/Garden.md")
        );
        assert_eq!(paths.wiki("notes/Plan.md", "Cafe\u{301}"), Some("Café.md"));
    }
}

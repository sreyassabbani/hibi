//! Reparses only the paragraph an edit is in, when that gives what a full parse would.
//!
//! A top-level paragraph with a blank line on each side carries no block state in or out, so
//! it parses the same alone as inside its note, along with the blank space after it. The edit
//! must leave only paragraphs there, one or several, and none of the few lines that reach
//! further:
//!
//! - a new blank line above the paragraph, which a block in a list item above can take in;
//! - an indented first line, which can join a list item or code block above;
//! - `$$`, which opens a formula that looks ahead past blank lines;
//! - `---` or `...`, which can open or close front matter.
//!
//! Everything else that reaches past a blank line (fences, comments, raw HTML, lists) makes the
//! paragraph parse as something other than a paragraph. The grammar doesn't resolve link
//! references or footnotes, so no paragraph depends on one elsewhere.
use crate::{blocks::BlockTree, session::Note, undo_tree::Splice};
use hibi_lezer_md::Parser;

impl Note {
    /// Records the latest edit for undo and brings the parsed nodes up to date.
    pub fn follow_edit(&mut self, now: u64, parser: &Parser) {
        let seen = self.tree.version();
        let splice = self.tree.observe(&self.edit, now);
        // The splice starts from the revision last seen, so the nodes must be from it too.
        let current = seen == Some(self.parsed_at.get());
        if !splice.is_some_and(|s| current && self.reparse_paragraph(s, parser)) {
            self.reparse(parser);
        }
    }

    /// Updates `nodes`, which are from the text before `splice`. False leaves them as they are,
    /// for a full parse.
    fn reparse_paragraph(&mut self, splice: Splice, parser: &Parser) -> bool {
        let Splice {
            at,
            removed,
            inserted,
        } = splice;
        if self.nodes.get().is_none() {
            return false;
        }
        self.tree_index();
        let text = &self.edit.text;
        let (Some(nodes), Some(tree)) = (self.nodes.get_mut(), self.block_tree.get()) else {
            return false;
        };
        let Some(root) = nodes.first() else {
            return false;
        };
        if root.kind != "Document" || root.to + inserted != text.len() + removed {
            return false;
        }
        // Without its closing line, an edit far below can still make front matter of the top.
        if text.trim_start_matches('\u{feff}').starts_with("---")
            && nodes.get(1).is_none_or(|n| n.kind != "Frontmatter")
        {
            return false;
        }
        let blocks = &tree.children[0];
        let next = blocks.partition_point(|&i| nodes[i].from <= at);
        if next == 0 {
            return false;
        }
        let i = blocks[next - 1];
        let old = &nodes[i];
        let after = blocks.get(next).copied().unwrap_or(nodes.len());
        // Only blank space lies between the paragraph and the next block, so an edit there,
        // such as typing after Enter, belongs to the paragraph's reparse.
        let limit = nodes.get(after).map_or(root.to, |n| n.from);
        if old.kind != "Paragraph" || at + removed > limit {
            return false;
        }
        let start = old.from;
        let edited = old.to.max(at + removed) + inserted - removed;
        let end = text[edited..].find('\n').map_or(text.len(), |n| edited + n);
        if !blank(&text[edited..end]) || !blank_before(text, start) || !blank_after(text, end) {
            return false;
        }
        let slice = &text[start..end];
        if slice.split('\n').any(reaches_further) {
            return false;
        }
        let Ok(mut parsed) = parser.parse(slice) else {
            return false;
        };
        let local = BlockTree::new(&parsed);
        let paragraphs = &local.children[0];
        let at_margin = |&p: &usize| {
            let from = parsed[p].from;
            parsed[p].kind == "Paragraph" && (from == 0 || slice[..from].ends_with('\n'))
        };
        // The blank lines above must stay as they are: an unclosed fence or formula in a list
        // item above takes them in. So the first paragraph still starts the region.
        if paragraphs.first().is_none_or(|&p| parsed[p].from != 0)
            || !paragraphs.iter().all(at_margin)
        {
            return false;
        }
        // The index stores only relationships. Keep it when the edit leaves the shape intact,
        // even though byte positions changed.
        let same_shape = parsed.len() - 1 == after - i
            && local.parent[1..]
                .iter()
                .zip(&tree.parent[i..after])
                .all(|(a, b)| a.map(|parent| if parent == 0 { 0 } else { i + parent - 1 }) == *b);
        for node in &mut parsed[1..] {
            node.from += start;
            node.to += start;
        }
        for node in &mut nodes[after..] {
            node.from = node.from + inserted - removed;
            node.to = node.to + inserted - removed;
        }
        nodes[0].to = text.len();
        nodes.splice(i..after, parsed.into_iter().skip(1));
        if !same_shape {
            self.block_tree.take();
        }
        self.headings.take();
        self.hits.take();
        self.frozen_reveal = None;
        self.parsed_at
            .set((self.edit.model_id(), self.edit.content_revision()));
        #[cfg(test)]
        {
            self.local_parses += 1;
        }
        true
    }
}

fn blank(line: &str) -> bool {
    line.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

/// Whether the line above the one starting at `at` is blank, if `at` starts a line.
fn blank_before(text: &str, at: usize) -> bool {
    if at == 0 {
        return true;
    }
    text[..at]
        .strip_suffix('\n')
        .is_some_and(|above| blank(above.rsplit('\n').next().unwrap_or_default()))
}

/// Whether the line below the one ending at `at` is blank, if `at` ends a line.
fn blank_after(text: &str, at: usize) -> bool {
    let rest = &text[at..];
    rest.is_empty()
        || rest
            .strip_prefix('\n')
            .is_some_and(|below| blank(below.split('\n').next().unwrap_or_default()))
}

/// Whether a line of a paragraph can change how text outside it reads.
fn reaches_further(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t', '\u{feff}']);
    line.starts_with("$$") || matches!(line.trim_end(), "---" | "...")
}

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;

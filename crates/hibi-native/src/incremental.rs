//! A single-line paragraph between blank lines has no block state to propagate.
//! Reparse its inline syntax and translate the unchanged suffix in place.
use crate::session::Note;
use hibi_lezer_md::Parser;
use std::ops::Range;

impl Note {
    pub fn extend_paragraph(&mut self, added: Range<usize>, parser: &Parser) -> bool {
        let text = &self.edit.text;
        if !text[added.clone()].bytes().all(|b| b.is_ascii_alphabetic()) {
            return false;
        }
        let Some(nodes) = self.nodes.get_mut() else {
            return false;
        };
        let Some(tree) = self.block_tree.get() else {
            return false;
        };
        let Some(root) = nodes.first() else {
            return false;
        };
        if root.kind != "Document" || root.to + added.len() != text.len() {
            return false;
        }
        let blocks = &tree.children[0];
        let next = blocks.partition_point(|&i| nodes[i].from <= added.start);
        if next == 0 {
            return false;
        }
        let i = blocks[next - 1];
        let p = &nodes[i];
        if p.kind != "Paragraph" || added.start > p.to {
            return false;
        }
        let start = p.from;
        let end = p.to + added.len();
        let line = &text[start..end];
        if !(start == 0 || text[..start].ends_with("\n\n"))
            || !(end == text.len() || text[end..].starts_with("\n\n"))
            || !line.as_bytes()[0].is_ascii_alphabetic()
            || line.contains(['\n', '\r', '$'])
        {
            return false;
        }
        let Ok(mut parsed) = parser.parse(line) else {
            return false;
        };
        let Some(paragraph) = parsed.get(1) else {
            return false;
        };
        if paragraph.kind != "Paragraph" || paragraph.from != 0 || paragraph.to != line.len() {
            return false;
        }
        let after = blocks.get(next).copied().unwrap_or(nodes.len());
        // The index stores only relationships. Reuse it when typing leaves
        // the paragraph's shape intact, even though byte positions changed.
        let same_shape = parsed.len() - 1 == after - i && {
            let local = crate::blocks::BlockTree::new(&parsed);
            local.parent[1..]
                .iter()
                .zip(&tree.parent[i..after])
                .all(|(a, b)| a.map(|parent| if parent == 0 { 0 } else { i + parent - 1 }) == *b)
        };
        for node in &mut parsed[1..] {
            node.from += start;
            node.to += start;
        }
        for node in &mut nodes[after..] {
            node.from += added.len();
            node.to += added.len();
        }
        nodes[0].to = text.len();
        nodes.splice(i..after, parsed.into_iter().skip(1));
        if !same_shape {
            self.block_tree.take();
        }
        self.headings.take();
        self.hits.take();
        self.frozen_reveal = None;
        true
    }
}

#[test]
fn local_paragraph_edits_match_full_parse() {
    use crate::session::{Origin, State};
    let mut state = State::load(None).unwrap();
    let source = "# Heading\n\nA **link** to [here](a) 🌱\n\n- item\n";
    state.add("test.md".into(), Origin::Draft, source.into());
    let n = &mut state.notes[0];
    for word in ["link", "here", "🌱"] {
        n.tree_index();
        let at = n.edit.text.find(word).unwrap();
        n.edit.text.insert_str(at, "new");
        assert!(n.extend_paragraph(at..at + 3, &state.parser));
        assert_eq!(n.nodes(), state.parser.parse(&n.edit.text).unwrap());
    }
    n.tree_index();
    n.edit.text.insert(0, '#');
    assert!(!n.extend_paragraph(0..1, &state.parser));
}

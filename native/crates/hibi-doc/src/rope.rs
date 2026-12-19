// The persistent summary contract comes from src/shared/source-buffer.ts.
// This implementation indexes UTF-16 leaves with an AVL tree.
use std::{ops::Range, sync::Arc};

use crate::TextMetrics;

const LEAF_UNITS: usize = 1024;
pub(crate) type Root = Option<Arc<Node>>;

#[derive(Debug)]
pub(crate) struct Node {
    pub metrics: TextMetrics,
    height: u32,
    content: Content,
}

#[derive(Debug)]
enum Content {
    Leaf(Box<[u16]>),
    Branch { left: Arc<Node>, right: Arc<Node> },
}

fn leaf(units: &[u16]) -> Arc<Node> {
    Arc::new(Node {
        metrics: TextMetrics::scan(units),
        height: 1,
        content: Content::Leaf(units.into()),
    })
}

fn branch(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    Arc::new(Node {
        metrics: left.metrics.then(right.metrics),
        height: 1 + left.height.max(right.height),
        content: Content::Branch { left, right },
    })
}

impl Node {
    fn children(&self) -> (&Arc<Node>, &Arc<Node>) {
        match &self.content {
            Content::Branch { left, right } => (left, right),
            Content::Leaf(_) => unreachable!("a leaf has height one"),
        }
    }

    pub fn prefix(&self, position: usize) -> TextMetrics {
        if position == self.metrics.raw_units {
            return self.metrics;
        }
        match &self.content {
            Content::Leaf(units) => TextMetrics::scan(&units[..position]),
            Content::Branch { left, right } => {
                let middle = left.metrics.raw_units;
                if position <= middle {
                    left.prefix(position)
                } else {
                    left.metrics.then(right.prefix(position - middle))
                }
            }
        }
    }

    pub fn unit_at(&self, position: usize) -> Option<u16> {
        match &self.content {
            Content::Leaf(units) => units.get(position).copied(),
            Content::Branch { left, right } => {
                let middle = left.metrics.raw_units;
                if position < middle {
                    left.unit_at(position)
                } else {
                    right.unit_at(position - middle)
                }
            }
        }
    }

    // Find the first raw boundary at which a monotonic measure reaches the target.
    pub fn seek(&self, target: usize, measure: fn(TextMetrics) -> usize) -> usize {
        let mut node = self;
        let mut prefix = TextMetrics::default();
        loop {
            match &node.content {
                Content::Branch { left, right } => {
                    let middle = prefix.then(left.metrics);
                    if measure(middle) >= target {
                        node = left;
                    } else {
                        prefix = middle;
                        node = right;
                    }
                }
                Content::Leaf(units) => {
                    for &unit in units {
                        if measure(prefix) >= target {
                            break;
                        }
                        prefix.push(unit);
                    }
                    return prefix.raw_units;
                }
            }
        }
    }
}

pub(crate) fn build(units: &[u16]) -> Root {
    match units.len() {
        0 => None,
        1..=LEAF_UNITS => Some(leaf(units)),
        length => {
            let (left, right) = units.split_at(length / 2);
            Some(branch(build(left).unwrap(), build(right).unwrap()))
        }
    }
}

fn balance(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    if left.height > right.height + 1 {
        let (outer, inner) = left.children();
        if inner.height > outer.height {
            let (first, second) = inner.children();
            return branch(
                branch(Arc::clone(outer), Arc::clone(first)),
                branch(Arc::clone(second), right),
            );
        }
        return branch(Arc::clone(outer), branch(Arc::clone(inner), right));
    }
    if right.height > left.height + 1 {
        let (inner, outer) = right.children();
        if inner.height > outer.height {
            let (first, second) = inner.children();
            return branch(
                branch(left, Arc::clone(first)),
                branch(Arc::clone(second), Arc::clone(outer)),
            );
        }
        return branch(branch(left, Arc::clone(inner)), Arc::clone(outer));
    }
    branch(left, right)
}

fn join(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    if left.height > right.height + 1 {
        let (outer, inner) = left.children();
        return balance(Arc::clone(outer), join(Arc::clone(inner), right));
    }
    if right.height > left.height + 1 {
        let (inner, outer) = right.children();
        return balance(join(left, Arc::clone(inner)), Arc::clone(outer));
    }
    branch(left, right)
}

fn concat(left: Root, right: Root) -> Root {
    match (left, right) {
        (Some(left), Some(right)) => Some(join(left, right)),
        (Some(node), None) | (None, Some(node)) => Some(node),
        (None, None) => None,
    }
}

fn split(root: Root, position: usize) -> (Root, Root) {
    let Some(node) = root else {
        return (None, None);
    };
    if position == 0 {
        return (None, Some(node));
    }
    if position == node.metrics.raw_units {
        return (Some(node), None);
    }
    match &node.content {
        Content::Leaf(units) => (
            Some(leaf(&units[..position])),
            Some(leaf(&units[position..])),
        ),
        Content::Branch { left, right } => {
            let middle = left.metrics.raw_units;
            match position.cmp(&middle) {
                std::cmp::Ordering::Less => {
                    let (before, after) = split(Some(Arc::clone(left)), position);
                    (before, concat(after, Some(Arc::clone(right))))
                }
                std::cmp::Ordering::Equal => (Some(Arc::clone(left)), Some(Arc::clone(right))),
                std::cmp::Ordering::Greater => {
                    let (before, after) = split(Some(Arc::clone(right)), position - middle);
                    (concat(Some(Arc::clone(left)), before), after)
                }
            }
        }
    }
}

pub(crate) fn replace(root: Root, range: Range<usize>, insert: &[u16]) -> Root {
    // Keep a run of nearby keystrokes in one leaf while its capacity permits.
    if let Some(node) = &root
        && let Some(replacement) = replace_in_leaf(node, &range, insert)
    {
        return Some(replacement);
    }
    let (before, rest) = split(root, range.start);
    let (_, after) = split(rest, range.end - range.start);
    concat(concat(before, build(insert)), after)
}

fn replace_in_leaf(node: &Node, range: &Range<usize>, insert: &[u16]) -> Option<Arc<Node>> {
    match &node.content {
        Content::Leaf(units) => {
            let length = units.len() - range.len() + insert.len();
            if !(1..=LEAF_UNITS).contains(&length) {
                return None;
            }
            let mut replacement = Vec::with_capacity(length);
            replacement.extend_from_slice(&units[..range.start]);
            replacement.extend_from_slice(insert);
            replacement.extend_from_slice(&units[range.end..]);
            Some(Arc::new(Node {
                metrics: TextMetrics::scan(&replacement),
                height: 1,
                content: Content::Leaf(replacement.into_boxed_slice()),
            }))
        }
        Content::Branch { left, right } => {
            let middle = left.metrics.raw_units;
            if range.end <= middle
                && let Some(new_left) = replace_in_leaf(left, range, insert)
            {
                return Some(branch(new_left, Arc::clone(right)));
            }
            if range.start >= middle {
                let local = range.start - middle..range.end - middle;
                return replace_in_leaf(right, &local, insert)
                    .map(|new_right| branch(Arc::clone(left), new_right));
            }
            None
        }
    }
}

pub(crate) struct Chunks<'a> {
    pending: Vec<(&'a Node, usize)>,
    range: Range<usize>,
}

impl<'a> Chunks<'a> {
    pub fn new(root: &'a Root, range: Range<usize>) -> Self {
        let mut pending = Vec::new();
        if !range.is_empty()
            && let Some(node) = root.as_deref()
        {
            pending.push((node, 0));
        }
        Self { pending, range }
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = &'a [u16];

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((node, start)) = self.pending.pop() {
            match &node.content {
                Content::Branch { left, right } => {
                    let middle = start + left.metrics.raw_units;
                    if self.range.end > middle {
                        self.pending.push((right, middle));
                    }
                    if self.range.start < middle {
                        self.pending.push((left, start));
                    }
                }
                Content::Leaf(units) => {
                    let from = self.range.start.saturating_sub(start);
                    let to = units.len().min(self.range.end - start);
                    return Some(&units[from..to]);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(node: &Node) {
        match &node.content {
            Content::Leaf(units) => {
                assert!((1..=LEAF_UNITS).contains(&units.len()));
                assert_eq!(node.height, 1);
                assert_eq!(node.metrics, TextMetrics::scan(units));
            }
            Content::Branch { left, right } => {
                assert!(left.height.abs_diff(right.height) <= 1);
                assert_eq!(node.height, 1 + left.height.max(right.height));
                assert_eq!(node.metrics, left.metrics.then(right.metrics));
                check(left);
                check(right);
            }
        }
    }

    #[test]
    fn fragmented_replacements_keep_shared_snapshots_and_balanced_paths() {
        let mut expected = vec![b'x' as u16; 16_384];
        let original = build(&expected);
        let mut root = original.clone();
        let mut seed = 0xa714_u32;
        let mut random = |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % limit
        };

        for _ in 0..800 {
            let from = random(expected.len() + 1);
            let removed = random((expected.len() - from).min(75) + 1);
            let insert = [0xd83d, 0xde00, 13, 10].repeat(random(30));
            let range = from..from + removed;
            root = replace(root, range.clone(), &insert);
            expected.splice(range, insert);
            check(root.as_deref().unwrap());
            assert_eq!(root.as_ref().unwrap().metrics, TextMetrics::scan(&expected));
        }

        for _ in 0..120 {
            let from = random(expected.len() + 1);
            let removed = random((expected.len() - from).min(2000) + 1);
            let range = from..from + removed;
            root = replace(root, range.clone(), &[]);
            expected.drain(range);
            if let Some(node) = root.as_deref() {
                check(node);
                assert_eq!(node.metrics, TextMetrics::scan(&expected));
            }
        }
        let actual: Vec<_> = Chunks::new(&root, 0..expected.len())
            .flatten()
            .copied()
            .collect();
        assert_eq!(actual, expected);
        assert!(
            Chunks::new(&original, 0..16_384)
                .flatten()
                .all(|&unit| unit == b'x' as u16)
        );
    }
}

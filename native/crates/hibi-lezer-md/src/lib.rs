//! Interim live-preview parser backed by the bundled Lezer grammars.

use std::cell::RefCell;
use std::sync::OnceLock;

use rquickjs::{Context, Function, Result, Runtime};

mod properties;

pub struct MarkdownHtml(Context);

impl MarkdownHtml {
    pub fn new() -> Result<Self> {
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(128 * 1024 * 1024);
        let context = Context::full(&runtime)?;
        context.with(|ctx| ctx.eval::<(), _>(include_str!("export.js")))?;
        Ok(Self(context))
    }

    /// The trusted renderer calls back for every link or image. Note text is always data.
    pub fn render(
        &self,
        source: &str,
        resolve: impl Fn(String, String) -> String + 'static,
    ) -> Result<String> {
        self.0.with(|ctx| {
            let render: Function = ctx.globals().get("exportMarkdown")?;
            render.call((source, rquickjs::function::Func::from(resolve)))
        })
    }
}

/// One Lezer node, including markup nodes, in document preorder.
/// Offsets are half-open UTF-8 byte positions in the original source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: &'static str,
    pub from: usize,
    pub to: usize,
}

/// Reuse one context per editor worker. Only the bundled parser runs as code.
pub struct Parser {
    context: Context,
    /// What [`Parser::edit`] parsed last. The JavaScript side holds the matching tree.
    last: RefCell<String>,
}

impl Parser {
    pub fn new() -> Result<Self> {
        let context = Context::full(&Runtime::new()?)?;
        context.with(|ctx| ctx.eval::<(), _>(include_str!("preview.js")))?;
        Ok(Self {
            context,
            last: RefCell::default(),
        })
    }

    /// Parses `source` from scratch, without disturbing the note being edited.
    pub fn parse(&self, source: &str) -> Result<Vec<Span>> {
        let nodes = self.context.with(|ctx| {
            let parse: Function = ctx.globals().get("previewSpans")?;
            parse.call((source,))
        })?;
        self.spans(source, nodes)
    }

    /// Parses the note being edited. Lezer reuses its last tree outside the part that changed
    /// since the previous call, so a keystroke costs about the same in any size of note.
    /// Another note's text is just a large change.
    pub fn edit(&self, source: &str) -> Result<Vec<Span>> {
        let mut last = self.last.borrow_mut();
        let (from, to_old, to_new) = changed(&last, source);
        let utf16 = |text: &str| text.encode_utf16().count();
        let from_16 = utf16(&source[..from]);
        let to_old_16 = from_16 + utf16(&last[from..to_old]);
        let to_new_16 = from_16 + utf16(&source[from..to_new]);
        let nodes = self.context.with(|ctx| {
            let parse: Function = ctx.globals().get("previewEdit")?;
            parse.call((source, from_16, to_old_16, to_new_16))
        })?;
        last.clear();
        last.push_str(source);
        self.spans(source, nodes)
    }

    /// Turns the flat `kind, from, to` triples into spans.
    fn spans(&self, source: &str, nodes: Vec<usize>) -> Result<Vec<Span>> {
        let kinds = self.kinds()?;
        // Lezer indexes UTF-16. Only non-ASCII notes need a translation table.
        let offsets = (!source.is_ascii()).then(|| {
            source
                .char_indices()
                .flat_map(|(i, ch)| std::iter::repeat_n(i, ch.len_utf16()))
                .chain([source.len()])
                .collect::<Vec<_>>()
        });
        let byte = |i: usize| offsets.as_ref().map_or(i, |table| table[i]);
        Ok(nodes
            .chunks_exact(3)
            .map(|node| Span {
                kind: kinds[node[0]],
                from: byte(node[1]),
                to: byte(node[2]),
            })
            .collect())
    }

    /// The bundled grammar's node names. There is one grammar, so they live for the process.
    fn kinds(&self) -> Result<&'static [&'static str]> {
        static KINDS: OnceLock<Vec<&'static str>> = OnceLock::new();
        if let Some(kinds) = KINDS.get() {
            return Ok(kinds);
        }
        let names: Vec<String> = self.context.with(|ctx| {
            let kinds: Function = ctx.globals().get("previewKinds")?;
            kinds.call(())
        })?;
        Ok(KINDS.get_or_init(|| {
            names
                .into_iter()
                .map(|name| &*Box::leak(name.into_boxed_str()))
                .collect()
        }))
    }
}

/// The smallest range that differs: where it starts, and where it ends in `old` and in `new`.
fn changed(old: &str, new: &str) -> (usize, usize, usize) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut from = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !(old.is_char_boundary(from) && new.is_char_boundary(from)) {
        from -= 1;
    }
    let (left, right) = (&a[from..], &b[from..]);
    let mut tail = left
        .iter()
        .rev()
        .zip(right.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    while !(old.is_char_boundary(a.len() - tail) && new.is_char_boundary(b.len() - tail)) {
        tail -= 1;
    }
    (from, a.len() - tail, b.len() - tail)
}

pub fn parse(source: &str) -> Result<Vec<Span>> {
    Parser::new()?.parse(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_markup_after_astral_text() {
        let source = "# 🌿 **a *b*** [x](url)";
        let spans = parse(source).unwrap();
        for (kind, text) in [
            ("ATXHeading1", source),
            ("HeaderMark", "#"),
            ("StrongEmphasis", "**a *b***"),
            ("Emphasis", "*b*"),
            ("Link", "[x](url)"),
            ("URL", "url"),
        ] {
            let span = spans.iter().find(|s| s.kind == kind).unwrap();
            assert_eq!(&source[span.from..span.to], text);
        }
    }

    #[test]
    fn code_is_opaque_and_reparsing_drops_old_nodes() {
        let parser = Parser::new().unwrap();
        let source = "`*a*`\n\n```rs\n[x](url)\n```";
        let spans = parser.parse(source).unwrap();
        assert!(!spans.iter().any(|s| matches!(s.kind, "Emphasis" | "Link")));
        let code = spans
            .iter()
            .filter(|s| matches!(s.kind, "InlineCode" | "FencedCode"))
            .map(|s| &source[s.from..s.to])
            .collect::<Vec<_>>();
        assert_eq!(code, ["`*a*`", "```rs\n[x](url)\n```"]);
        let updated = parser.parse("[[target]]").unwrap();
        assert!(updated.iter().any(|s| s.kind == "WikiTarget"));
        assert!(!updated.iter().any(|s| s.kind == "FencedCode"));
    }

    #[test]
    fn frontmatter_uses_the_yaml_mapping_and_keeps_markdown_offsets() {
        let parser = Parser::new().unwrap();
        let yaml = "\u{feff}---\r\n{ title: '🌿 # Not a heading', link: '[[Hidden]]' }\r\n...";
        let raw = format!("{yaml}\r\n\r\n# Show this");
        let spans = parser.edit(&raw).unwrap();
        assert_eq!(spans, parser.parse(&raw).unwrap());
        assert_eq!(
            spans[1],
            Span {
                kind: "Frontmatter",
                from: 0,
                to: yaml.len()
            }
        );
        assert!(!spans.iter().any(|n| n.kind == "WikiLink"));
        assert!(
            spans
                .iter()
                .any(|n| n.kind == "ATXHeading1" && &raw[n.from..n.to] == "# Show this")
        );

        let divider = "---\n\nParagraph\n---";
        let spans = parser.edit(divider).unwrap();
        assert_eq!(spans, parser.parse(divider).unwrap());
        assert!(!spans.iter().any(|n| n.kind == "Frontmatter"));
        assert!(spans.iter().any(|n| n.kind == "SetextHeading2"));
    }

    /// Edits a note in many random ways. After each one the reused tree must match a fresh parse.
    #[test]
    fn incremental_parses_match_full_ones() {
        let parser = Parser::new().unwrap();
        let mut text = "# Títle 🌿\n\nA **bold** [[link|alias]] and ==mark==.\n\n- one\n  - two\n- [ ] task\n\n> quote\n> more\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```rs\nlet x = 1;\n```\n\n[ref]: /x\n\nInline $x^2$ and $$y$$.\n\n$$\n\\frac12\n$$\n\nEnd [ref].\n".repeat(4);
        let pieces = [
            "a",
            "\n",
            "\n\n",
            "**",
            "`",
            "```\n",
            "# ",
            "- ",
            "> ",
            "[[",
            "]]",
            "|",
            "==",
            "é",
            "🌿",
            "    ",
            "---\n",
            "$",
            "$$",
            "$$\nx\n$$\n",
            "[ref]: /y\n",
            "<!-- ",
            "-->",
        ];
        // A fixed linear congruential sequence keeps failures repeatable.
        let mut seed: usize = 7;
        let mut next = |below: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % below.max(1)
        };
        for step in 0..600 {
            let boundary = |text: &str, mut at: usize| {
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let from = boundary(&text, next(text.len() + 1));
            let to = boundary(&text, (from + next(4) * next(12)).min(text.len())).max(from);
            let piece = if next(3) == 0 {
                ""
            } else {
                pieces[next(pieces.len())]
            };
            text.replace_range(from..to, piece);
            assert_eq!(
                parser.edit(&text).unwrap(),
                parser.parse(&text).unwrap(),
                "step {step}: {piece:?} over {from}..{to}"
            );
        }
        // Switching to another note is one big change.
        assert_eq!(
            parser.edit("# B\n").unwrap(),
            parser.parse("# B\n").unwrap()
        );
        assert_eq!(parser.edit("").unwrap(), parser.parse("").unwrap());
    }
}

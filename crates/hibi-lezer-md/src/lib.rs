//! Reads Markdown: the editor's parser, and the HTML that exports are made of.
//!
//! The editor's grammar is Rust. Exports and edits to YAML properties still run JavaScript in
//! QuickJS, which starts the first time one of them is needed.

use std::cell::OnceCell;

use rquickjs::{Context, Function, Result, Runtime};

mod frontmatter;
mod grammar;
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

/// One node of a parsed note, including markup, in document preorder.
/// Offsets are half-open UTF-8 byte positions in the original source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: &'static str,
    pub from: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct Parser {
    /// The last front matter found, which typing below it leaves alone.
    frontmatter: frontmatter::Last,
    /// Runs the YAML library behind the properties panel.
    yaml: OnceCell<Context>,
}

impl Parser {
    pub fn new() -> Result<Self> {
        Ok(Self::default())
    }

    /// Every node of `source`, parents before children.
    pub fn parse(&self, source: &str) -> Result<Vec<Span>> {
        let end = self.frontmatter.end(source);
        let mut spans = Vec::new();
        if end == 0 {
            flatten(&grammar::parse(source), 0, 0, &mut 0, &mut spans);
        } else if frontmatter::splits(source, end) {
            let body = grammar::parse(&source[end..]);
            flatten(&body, end, end, &mut 0, &mut spans);
        } else {
            let body = frontmatter::hide(source, end);
            flatten(&grammar::parse(&body), end, 0, &mut 0, &mut spans);
        }
        Ok(spans)
    }

    fn yaml(&self) -> Result<&Context> {
        if let Some(context) = self.yaml.get() {
            return Ok(context);
        }
        let context = Context::full(&Runtime::new()?)?;
        context.with(|ctx| ctx.eval::<(), _>(include_str!("properties.js")))?;
        Ok(self.yaml.get_or_init(|| context))
    }
}

/// Lists a tree's nodes, whose text starts at `offset`. A `#tag` in a heading or link is part
/// of it, not a tag.
fn flatten(
    node: &grammar::Node,
    frontmatter: usize,
    offset: usize,
    opaque: &mut usize,
    spans: &mut Vec<Span>,
) {
    use grammar::Kind;

    let kind = node.kind.name();
    if matches!(node.kind, Kind::Link | Kind::Image)
        || kind.starts_with("ATXHeading")
        || kind.starts_with("SetextHeading")
    {
        *opaque = node.to.max(*opaque);
    }
    if node.kind == Kind::Hashtag && node.from < *opaque {
        return;
    }
    spans.push(Span {
        kind,
        // The document starts where the note does.
        from: if node.kind == Kind::Document {
            node.from
        } else {
            node.from + offset
        },
        to: node.to + offset,
    });
    if spans.len() == 1 && frontmatter > 0 {
        spans.push(Span {
            kind: "Frontmatter",
            from: 0,
            to: frontmatter,
        });
    }
    for child in &node.children {
        flatten(child, frontmatter, offset, opaque, spans);
    }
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
        let spans = parser.parse(&raw).unwrap();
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
        let spans = parser.parse(divider).unwrap();
        assert!(!spans.iter().any(|n| n.kind == "Frontmatter"));
        assert!(spans.iter().any(|n| n.kind == "SetextHeading2"));
    }

    /// Nodes nest and drop recursively, so absurd notes must not exhaust a worker's stack.
    #[test]
    fn deep_nesting_is_survivable_and_quick() {
        for source in [
            ">".repeat(100_000),
            "> ".repeat(50_000),
            "- ".repeat(50_000),
            "*a ".repeat(5_000) + &"a* ".repeat(5_000),
            "**a ".repeat(5_000) + &"a** ".repeat(5_000),
            "![".repeat(50_000) + &"](x)".repeat(50_000),
            "[".repeat(100_000),
            "$a ".repeat(50_000),
            "`".repeat(50_001) + "a",
            "<a ".repeat(50_000),
            "a|".repeat(50_000),
            "==a ".repeat(50_000),
        ] {
            let name = &source[..8].to_owned();
            let started = std::time::Instant::now();
            parse(&source).unwrap();
            let took = started.elapsed();
            assert!(took.as_secs() < 5, "{name:?} took {took:?}");
        }
    }
}

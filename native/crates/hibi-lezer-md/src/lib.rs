//! Interim live-preview parser backed by the bundled Lezer grammars.
use rquickjs::{Context, Function, Result, Runtime, prelude::List};

/// One Lezer node, including markup nodes, in document preorder.
/// Offsets are half-open UTF-8 byte positions in the original source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: String,
    pub from: usize,
    pub to: usize,
}

/// Reuse one context per editor worker. Only the bundled parser runs as code.
pub struct Parser(Context);

impl Parser {
    pub fn new() -> Result<Self> {
        let context = Context::full(&Runtime::new()?)?;
        context.with(|ctx| ctx.eval::<(), _>(include_str!("preview.js")))?;
        Ok(Self(context))
    }

    pub fn parse(&self, source: &str) -> Result<Vec<Span>> {
        let nodes: Vec<List<(String, usize, usize)>> = self.0.with(|ctx| {
            let parse: Function = ctx.globals().get("previewSpans")?;
            parse.call((source,))
        })?;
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
            .into_iter()
            .map(|List((kind, from, to))| Span {
                kind,
                from: byte(from),
                to: byte(to),
            })
            .collect())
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
        assert!(
            !spans
                .iter()
                .any(|s| matches!(s.kind.as_str(), "Emphasis" | "Link"))
        );
        let code = spans
            .iter()
            .filter(|s| matches!(s.kind.as_str(), "InlineCode" | "FencedCode"))
            .map(|s| &source[s.from..s.to])
            .collect::<Vec<_>>();
        assert_eq!(code, ["`*a*`", "```rs\n[x](url)\n```"]);
        let updated = parser.parse("[[target]]").unwrap();
        assert!(updated.iter().any(|s| s.kind == "WikiTarget"));
        assert!(!updated.iter().any(|s| s.kind == "FencedCode"));
    }
}

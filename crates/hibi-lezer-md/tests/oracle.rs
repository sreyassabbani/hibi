//! Checks the grammar against the JavaScript parsers it was ported from, node for node.
//!
//! Set `HIBI_CORPUS` to a folder of notes to compare those too, and `HIBI_FUZZ` to how many
//! random notes to try.

use hibi_lezer_md::{Parser, Span};
use rquickjs::{Context, Function, Runtime};

struct Oracle {
    context: Context,
    kinds: Vec<String>,
}

impl Oracle {
    fn new() -> Self {
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        let kinds = context.with(|ctx| {
            ctx.eval::<(), _>(include_str!("oracle.js")).unwrap();
            let kinds: Function = ctx.globals().get("previewKinds").unwrap();
            kinds.call(()).unwrap()
        });
        Self { context, kinds }
    }

    fn parse(&self, source: &str) -> Vec<(&str, usize, usize)> {
        let nodes: Vec<usize> = self.context.with(|ctx| {
            let parse: Function = ctx.globals().get("previewSpans").unwrap();
            parse.call((source,)).unwrap()
        });
        // JavaScript counts UTF-16 units.
        let bytes: Vec<usize> = source
            .char_indices()
            .flat_map(|(i, ch)| std::iter::repeat_n(i, ch.len_utf16()))
            .chain([source.len()])
            .collect();
        nodes
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[kind, from, to]| (self.kinds[kind].as_str(), bytes[from], bytes[to]))
            .collect()
    }

    /// The first difference, if there is one.
    fn differs(&self, parser: &Parser, source: &str) -> Option<String> {
        let ours = parser.parse(source).unwrap();
        let ours: Vec<_> = ours
            .iter()
            .map(|Span { kind, from, to }| (*kind, *from, *to))
            .collect();
        let theirs = self.parse(source);
        if ours == theirs {
            return None;
        }
        let at = ours.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
        Some(format!(
            "node {at}: ours {:?}, theirs {:?}",
            ours.get(at..ours.len().min(at + 3)),
            theirs.get(at..theirs.len().min(at + 3))
        ))
    }

    /// The smallest part of `source` that still differs, by whole characters.
    fn shrink(&self, parser: &Parser, source: &str) -> String {
        let mut chars: Vec<char> = source.chars().collect();
        let mut size = chars.len() / 2;
        while size > 0 {
            let mut at = 0;
            while at < chars.len() {
                let mut fewer = chars.clone();
                fewer.drain(at..(at + size).min(chars.len()));
                let text: String = fewer.iter().collect();
                if self.differs(parser, &text).is_some() {
                    chars = fewer;
                } else {
                    at += size;
                }
            }
            size /= 2;
        }
        chars.into_iter().collect()
    }

    fn check(&self, parser: &Parser, source: &str, name: &str) {
        if self.differs(parser, source).is_some() {
            let small = self.shrink(parser, source);
            panic!(
                "{name}: {small:?}\n{}",
                self.differs(parser, &small).unwrap_or_default()
            );
        }
    }
}

/// Every construct the grammar knows, and the corners between them.
const PIECES: &[&str] = &[
    "a",
    "b c",
    " ",
    "  ",
    "    ",
    "\t",
    "\n",
    "\n",
    "\n",
    "\n\n",
    "\r\n",
    "é",
    "🌿",
    "\u{a0}",
    "“",
    "**",
    "*",
    "_",
    "__",
    "***",
    "~~",
    "~",
    "`",
    "``",
    "```\n",
    "```rs\n",
    "~~~\n",
    "# ",
    "## ",
    " #",
    "#tag",
    " #a/b",
    "- ",
    "* ",
    "+ ",
    "-",
    "1. ",
    "2) ",
    "10. ",
    "- [ ] ",
    "- [x] ",
    "> ",
    ">",
    "[[",
    "]]",
    "![[",
    "|",
    "[",
    "]",
    "(",
    ")",
    "![",
    "](",
    "](x)",
    "](<a b> \"t\")",
    "[ref]",
    "[ref]: /x\n",
    "[ref]: /x 'title'\n",
    "[^1]",
    ": ",
    "==",
    "=",
    "===\n",
    "---\n",
    "--- ",
    "***\n",
    "| a | b |\n",
    "| - | - |\n",
    "|-|:-:|\n",
    "a | b\n",
    "\\",
    "\\|",
    "\\*",
    "\\\n",
    "  \n",
    "$",
    "$$",
    "$$\n",
    "$$$\n",
    "$x$",
    "$$\nx\n$$\n",
    "$x$2",
    "<",
    ">",
    "<b>",
    "</b>",
    "<div>\n",
    "</div>\n",
    "<!-- ",
    "-->",
    "<!--x-->",
    "<?",
    "?>",
    "<script>",
    "</script>",
    "<!A",
    "<![CDATA[",
    "]]>",
    "<a href='x'>",
    "<https://x.y>",
    "<a@b.c>",
    "www.a.b",
    "https://a.b/c_d",
    "http://a_b.c",
    "a@b.c",
    "mailto:a@b.c",
    "xmpp:a@b.c/d",
    "&amp;",
    "&#1;",
    "&#x1F;",
    "&",
    ";",
    ".",
    ",",
    "!",
    "?",
    "_a",
    "word",
    "x_y",
    "%%",
    "'",
    "\"",
    ":",
    "/",
    "0",
    "{",
    "}",
    "@",
    "^",
    "+",
];

struct Random(u64);

impl Random {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % below.max(1)
    }
}

#[test]
fn random_notes_parse_alike() {
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    let rounds = std::env::var("HIBI_FUZZ").map_or(3000, |n| n.parse().unwrap());
    let seed = std::env::var("HIBI_SEED").map_or(7, |n| n.parse().unwrap());
    let mut random = Random(seed);
    for round in 0..rounds {
        // Not at the start of the file, where `---` can open front matter. The YAML libraries
        // disagree on whether nonsense is a mapping.
        let mut source = String::from("\n");
        // A small palette repeats itself, which is what makes markup pair up.
        let palette: Vec<&str> = (0..2 + random.below(12))
            .map(|_| PIECES[random.below(PIECES.len())])
            .collect();
        for _ in 0..1 + random.below(40) {
            source.push_str(if random.below(5) == 0 {
                PIECES[random.below(PIECES.len())]
            } else {
                palette[random.below(palette.len())]
            });
        }
        oracle.check(&parser, &source, &format!("round {round}"));
    }
}

#[test]
fn front_matter_is_found_alike() {
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    for yaml in [
        "title: a",
        "title: 'a",
        "a: 1\na: 2",
        "- a",
        "just text",
        "",
        "# only a comment",
        "{a: 1}",
        "[a]",
        "a:\n  - b\n - c",
        "? a\n: b",
        "\"quoted\": 1",
        "&x a: 1",
        "!!map {a: 1}",
        "a: b: c",
        "\ttab: 1",
        "a: |\n  text\n  more",
        "%YAML 1.2",
        "tags: [a, b",
        "a : 1",
        "a:1",
        "a:\tb",
        "key: @at",
        "key: `tick`",
        "*alias : 1",
        "# note\na: 1",
    ] {
        for (open, close) in [
            ("---\n", "---\n"),
            ("--- \r\n", "...\r\n"),
            ("\u{feff}---\n", "---"),
        ] {
            let source = format!("{open}{yaml}\n{close}\n# Title\n[[link]]\n");
            oracle.check(&parser, &source, "front matter");
        }
    }
}

#[test]
fn real_notes_parse_alike() {
    let Some(folder) = std::env::var_os("HIBI_CORPUS") else {
        return;
    };
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    let mut folders = vec![std::path::PathBuf::from(folder)];
    let mut notes = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "md")
                && let Ok(source) = std::fs::read_to_string(&path)
            {
                notes += 1;
                oracle.check(&parser, &source, &path.display().to_string());
            }
        }
    }
    println!("{notes} notes");
}

/// The corners that long notes go wrong in: what is remembered between openers has to give the
/// same answer as reading ahead each time.
const HOSTILE: &[&str] = &[
    "a",
    " ",
    " ",
    "\n",
    "é",
    "🌿",
    "e\u{301}",
    "\u{a0}",
    "\u{feff}",
    "\\",
    "`",
    "``",
    "*",
    "**",
    "_",
    "~~",
    "[",
    "]",
    "![",
    "(",
    ")",
    "](",
    "[a](",
    "](<",
    "<",
    ">",
    "<aa:",
    "<a@",
    "<!A",
    "<!--",
    "-->",
    "<?",
    "?>",
    "<![CDATA[",
    "]]>",
    "\"",
    "'",
    " \"",
    " (",
    "$",
    "$$",
    "www.",
    "http://",
    "x.y",
    "a_b",
    ".",
    "/",
    ":",
    "1",
    "&",
    "&a;",
    "&#1;",
    "&#x1f;",
    ";",
    "==",
    "[a]: /x ",
    "- ",
    "> ",
    "|",
    "#t",
];

#[test]
fn hostile_notes_parse_alike() {
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    let rounds = std::env::var("HIBI_FUZZ").map_or(5000, |n| n.parse().unwrap());
    let seed = std::env::var("HIBI_SEED").map_or(11, |n| n.parse().unwrap());
    let mut random = Random(seed);
    for round in 0..rounds {
        let mut source = String::from("\n");
        let palette: Vec<&str> = (0..2 + random.below(8))
            .map(|_| HOSTILE[random.below(HOSTILE.len())])
            .collect();
        for _ in 0..1 + random.below(60) {
            source.push_str(palette[random.below(palette.len())]);
        }
        oracle.check(&parser, &source, &format!("hostile round {round}"));
    }
}

#[test]
fn repeated_openers_parse_alike() {
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    // Not `check`, whose shrinking takes too long at this size.
    let check = |source: String| {
        let name: String = source.chars().take(40).collect();
        assert_eq!(oracle.differs(&parser, &source), None, "{name:?}");
    };
    for unit in [
        "`a",
        "`a``b```c ",
        "*a ",
        "a* ",
        "**a* ",
        "*a _b ~~c ",
        "c~~ b_ a* ",
        "***a** b* ",
        "[",
        "]",
        "[a](",
        "[a](b) ",
        "![a](( ",
        "[a](x (",
        "[a](x \"",
        "[[a](b)]",
        "<!A",
        "<!--",
        "<?",
        "<![CDATA[",
        "<aa:",
        "<a b='",
        "$a ",
        "*a $b$ ",
        "[$a] ",
        "a.",
        "a@b.c_ ",
        "www.",
        "[www.a.b]",
        "[www.a.b/[c]",
        "a    ",
    ] {
        for close in [
            "", ")", "\")", ">", "-->", "]]>", "$", "a_b.c", "*", "]", "`",
        ] {
            check(format!("\n{}{close}", unit.repeat(300)));
        }
    }
    for last in ["", " x", "\"", "\" x", "\"\nmore"] {
        check(format!("[a]: /x \"{}{last}", "\nline \\\" (".repeat(300)));
        check(format!("[a]: /x\n\"{}{last}", "\nline".repeat(300)));
    }
}

/// The limits count UTF-16 units, at one to three bytes each.
#[test]
fn formula_limits_count_alike() {
    let (oracle, parser) = (Oracle::new(), Parser::new().unwrap());
    for filler in ["a", "é", "語", "🌿"] {
        let units = filler.encode_utf16().count();
        for limit in [10_000, 65_536] {
            for near in [limit - 3, limit - 2, limit - 1, limit, limit + 1, limit + 2] {
                let body = filler.repeat(near / units) + &"b".repeat(near % units);
                for source in [format!("\n$x $a{body}$ c"), format!("\nx $${body}$$ c")] {
                    let name = format!("{filler} at {near}");
                    assert_eq!(oracle.differs(&parser, &source), None, "{name}");
                }
            }
        }
    }
}

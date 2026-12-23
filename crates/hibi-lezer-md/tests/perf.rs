//! Long and hostile notes, which must stay quick. `cargo test --release -p hibi-lezer-md --test
//! perf -- --ignored --nocapture` prints the timings.

use std::time::Instant;

use hibi_lezer_md::Parser;

fn inputs() -> Vec<(&'static str, String)> {
    let normal = "A paragraph of **Markdown** with a [link](local.md) in it.\n\n";
    let normal = normal.repeat((1 << 20) / normal.len());
    let mut ticks = String::new();
    for size in 1..450 {
        ticks.push_str(&"`".repeat(size));
        ticks.push('a');
    }
    let n = 50_000;
    vec![
        ("normal 1 MiB", normal.clone()),
        (
            "frontmatter 1 MiB",
            format!("---\ntitle: a\n---\n\n{normal}"),
        ),
        ("` x50k", "`".repeat(n) + "a"),
        ("`a x50k", "`a".repeat(n)),
        ("unmatched backtick runs 100 KB", ticks),
        ("*a  x50k", "*a ".repeat(n)),
        ("a*  x50k", "a* ".repeat(n)),
        ("**a*  x50k", "**a* ".repeat(n)),
        (
            "*a _b  x20k, c_ x20k",
            "*a _b ".repeat(20_000) + &"c_ ".repeat(20_000),
        ),
        ("[ x50k", "[".repeat(n)),
        ("] x50k", "]".repeat(n)),
        ("*a*  x50k", "*a* ".repeat(n)),
        ("[a](b) x20k", "[a](b) ".repeat(20_000)),
        ("[a]( x20k", "[a](".repeat(20_000)),
        ("<!A x50k", "a ".to_owned() + &"<!A".repeat(n)),
        ("<!-- x50k", "a ".to_owned() + &"<!--".repeat(n)),
        ("<aa: x50k", "a ".to_owned() + &"<aa:".repeat(n)),
        ("$a  x50k", "$a ".repeat(n)),
        ("$a  x20k + closer", "$a ".repeat(20_000) + "b$"),
        ("*a $b$  x10k", "*a $b$ ".repeat(10_000)),
        ("100 KB word", "a".repeat(100_000)),
        ("100 KB base64", "aGVsbG8+d29ybGQ/".repeat(6_400)),
        ("100 KB dotted word", "a.".repeat(50_000)),
        ("spaces x100k", "a".to_owned() + &" ".repeat(100_000) + "b"),
        ("www.a_b x10k", "www.".repeat(10_000) + "a_b.c"),
        ("[ www.a.b] x5k", "[".to_owned() + &"www.a.b]".repeat(5_000)),
        ("10k-line [ paragraph", "[a] line of text\n".repeat(10_000)),
        (
            "10k-line [a]: /x \"",
            "[a]: /x \"".to_owned() + &"\nline of text".repeat(10_000),
        ),
    ]
}

#[test]
#[ignore = "a benchmark"]
fn bench() {
    let parser = Parser::new().unwrap();
    for (name, source) in inputs() {
        let mut best = f64::MAX;
        let started = Instant::now();
        for _ in 0..5 {
            let one = Instant::now();
            parser.parse(&source).unwrap();
            best = best.min(one.elapsed().as_secs_f64() * 1e3);
            if started.elapsed().as_secs() > 3 {
                break;
            }
        }
        println!("BENCH\t{name}\t{best:.2} ms");
    }
}

#[test]
fn hostile_notes_stay_quick() {
    let parser = Parser::new().unwrap();
    for (name, source) in inputs() {
        let started = Instant::now();
        parser.parse(&source).unwrap();
        let took = started.elapsed();
        assert!(took.as_secs() < 5, "{name:?} took {took:?}");
    }
}

/// Every node but the document and its paragraphs, with its text.
fn nodes(source: &str) -> Vec<(&'static str, &str)> {
    let spans = Parser::new().unwrap().parse(source).unwrap();
    spans
        .iter()
        .filter(|s| !matches!(s.kind, "Document" | "Paragraph"))
        .map(|s| (s.kind, &source[s.from..s.to]))
        .collect()
}

#[test]
fn long_notes_keep_their_nodes() {
    let n = 50_000;
    for source in [
        "a ".to_owned() + &"`".repeat(n),
        "*a ".repeat(n),
        "a* ".repeat(n),
        "[".repeat(n),
        "]".repeat(n),
        "a ".to_owned() + &"<!A".repeat(n),
        "$a ".repeat(n),
        "aGVsbG8".repeat(n / 3),
    ] {
        assert_eq!(nodes(&source), [], "{:?}", &source[..8]);
    }

    let source = "*🌿 e\u{301}* ".repeat(n);
    let found = nodes(&source);
    assert_eq!(found.len(), 3 * n);
    assert!(found.iter().step_by(3).all(|node| node.0 == "Emphasis"));
    assert_eq!(found[3 * n - 3].1, "*🌿 e\u{301}*");

    let source = "[a] 🌿 e\u{301}\n".repeat(10_000);
    let found = nodes(&source);
    assert_eq!(found.len(), 30_000);
    assert_eq!(
        found[..3],
        [("Link", "[a]"), ("LinkMark", "["), ("LinkMark", "]")]
    );

    let body = "🌿 **é**\n\n".repeat(n);
    for front in ["---\ntitle: a\n---", "\u{feff}---\r\ntitle: a\r\n..."] {
        for newline in ["\n\n", "\r\n\r\n"] {
            let source = format!("{front}{newline}{body}");
            let found = nodes(&source);
            assert_eq!(found[0], ("Frontmatter", front));
            assert_eq!(found.len(), 1 + 3 * n);
            assert_eq!(
                found[1..4],
                [
                    ("StrongEmphasis", "**é**"),
                    ("EmphasisMark", "**"),
                    ("EmphasisMark", "**")
                ]
            );
        }
    }
}

/// Front matter reads the same whether or not the rest can be parsed where it is.
#[test]
fn front_matter_keeps_offsets() {
    let parser = Parser::new().unwrap();
    let yaml = "---\ntitle: a\n---";
    for rest in [
        "",
        "\n",
        "\r\n",
        "  \n    code\n",
        "\n- a\n\n  $$\n  x\n  $$\n> [r]: /u\n# #t [l](u) #no",
        "\rtext\nmore",
        "\r\rtext",
    ] {
        let source = format!("{yaml}{rest}");
        // The same note with blank lines where the front matter was.
        let blank = format!("   \n        \n   {rest}");
        let mut with = parser.parse(&source).unwrap();
        assert_eq!(with.remove(1).kind, "Frontmatter", "{rest:?}");
        assert_eq!(with, parser.parse(&blank).unwrap(), "{rest:?}");
    }
}

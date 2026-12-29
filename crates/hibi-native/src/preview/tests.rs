use super::*;

fn light() -> &'static Colors {
    &hibi_theme::colorscheme(hibi_theme::DEFAULT_LIGHT)
        .unwrap()
        .colors
}

/// The preview of `source` with the caret in the first occurrence of `at`, or none (`""`) on the
/// last line.
fn preview(source: &str, at: &str) -> Preview {
    let nodes = hibi_lezer_md::parse(source).unwrap();
    let caret = if at.is_empty() {
        source.len()
    } else {
        source.find(at).expect("caret target") + 1
    };
    let from = source[..caret].rfind('\n').map_or(0, |i| i + 1);
    let to = source[caret..]
        .find('\n')
        .map_or(source.len(), |i| caret + i);
    Preview::new(source, &nodes, from..to, light())
}

fn hidden<'a>(source: &'a str, p: &Preview) -> Vec<&'a str> {
    let mut ranges = p.concealed.clone();
    ranges.sort_by_key(|r| r.start);
    ranges.iter().map(|r| &source[r.clone()]).collect()
}

fn replaced<'a>(source: &'a str, p: &'a Preview) -> Vec<(&'a str, &'a str)> {
    p.replacements
        .iter()
        .map(|(r, text)| (&source[r.clone()], text.as_str()))
        .collect()
}

/// The span styling the byte at `at`, merged the way Rune flattens overlapping spans.
fn style_at(p: &Preview, at: usize) -> Span {
    let mut merged = Span::new(at, at + 1);
    for span in p
        .styles
        .iter()
        .filter(|s| s.start as usize <= at && at < s.end as usize)
    {
        merged.weight = span.weight.or(merged.weight);
        merged.size = span.size.or(merged.size);
        merged.color = span.color.or(merged.color);
        merged.bg = span.bg.or(merged.bg);
        merged.underline = span.underline.or(merged.underline);
        merged.mono |= span.mono;
        merged.italic |= span.italic;
    }
    merged
}

fn rgb(c: hibi_theme::Rgba8) -> Color {
    color(c)
}

#[test]
fn hides_syntax_off_the_active_line_and_keeps_raw_offsets() {
    let source = "# 🪴 Garden\n\nRead **slowly**, try `x`, or [visit](https://example.org).";
    let on_heading = preview(source, "Garden");
    assert_eq!(
        hidden(source, &on_heading),
        ["**", "**", "`", "`", "[", "](https://example.org)"]
    );
    // On the paragraph's line, its markers stay and the heading's hide.
    let on_text = preview(source, "slowly");
    assert_eq!(hidden(source, &on_text), ["# "]);
}

#[test]
fn headings_use_electrons_sizes_weights_and_tracking() {
    let source = "# One\n\n## Two\n\n### Three\n\n#### Four\n\n##### Five\n\n###### Six\n\nend";
    let p = preview(source, "");
    for (name, size) in [
        ("One", 30.0),
        ("Two", 24.0),
        ("Three", 20.0),
        ("Four", 17.0),
        ("Five", 17.0),
        ("Six", 17.0),
    ] {
        let at = source.find(name).unwrap();
        let style = style_at(&p, at);
        assert_eq!(
            (style.size, style.weight),
            (Some(size), Some(600.0)),
            "{name}"
        );
        assert_eq!(style.color, Some(rgb(light().syntax_heading)));
    }
    assert!(
        p.spacing
            .iter()
            .any(|s| s.span_letter_spacing() == Some(-0.02 * 30.0))
    );
    assert_eq!(
        hidden(source, &p)
            .iter()
            .filter(|h| h.starts_with('#'))
            .count(),
        6
    );
    // Under the caret a heading keeps its marker, muted and 0.8em of the heading size.
    let p = preview(source, "Two");
    let mark = style_at(&p, source.find("## Two").unwrap());
    assert_eq!(
        (mark.size, mark.weight, mark.color),
        (Some(24.0 * 0.8), Some(400.0), Some(rgb(light().muted)))
    );
    assert!(!hidden(source, &p).contains(&"## "));
}

#[test]
fn setext_headings_hide_their_underline() {
    let source = "Title\n=====\n\nend";
    let p = preview(source, "");
    assert_eq!(
        hidden(source, &p),
        ["\n====="]
            .iter()
            .chain(&[""; 0])
            .copied()
            .collect::<Vec<_>>()
    );
    assert_eq!(style_at(&p, 0).size, Some(30.0));
}

#[test]
fn emphasis_strong_strike_highlight_and_code() {
    let source = "a *em* **strong** ~~gone~~ ==marked== `code` end\n\nlast";
    let p = preview(source, "");
    let em = source.find("em").unwrap();
    assert!(style_at(&p, em).italic);
    assert_eq!(
        style_at(&p, source.find("strong").unwrap()).weight,
        Some(700.0)
    );
    assert_eq!(
        p.strikes,
        [(
            source.find("gone").unwrap(),
            source.find("gone").unwrap() + 4,
            None
        )]
    );
    let marked = style_at(&p, source.find("marked").unwrap());
    assert_eq!(marked.bg, Some(mark_bg()));
    assert_eq!(marked.color, Some(mark_ink()));
    let code = style_at(&p, source.find("code").unwrap());
    assert!(code.mono);
    assert_eq!(code.size, Some(16.0 * 0.85));
    assert_eq!(code.bg, Some(rgb(light().code_background)));
    assert_eq!(code.color, Some(rgb(light().code_ink)));
    assert_eq!(
        hidden(source, &p),
        ["*", "*", "**", "**", "~~", "~~", "==", "==", "`", "`"]
    );
    // On the line they stay, muted.
    let p = preview(source, "strong");
    assert_eq!(hidden(source, &p), [""; 0]);
    assert_eq!(
        style_at(&p, source.find("**strong").unwrap()).color,
        Some(rgb(light().muted))
    );
}

#[test]
fn strong_in_a_heading_is_bolder_than_the_heading() {
    let source = "# a **b**\n\nend";
    let p = preview(source, "");
    assert_eq!(style_at(&p, source.find('b').unwrap()).weight, Some(900.0));
}

#[test]
fn links_show_their_text_and_open_their_url() {
    let source = "[Hibi](https://docs.hibi.garden/) and [ref][r] and <https://example.org>\n\nend";
    let p = preview(source, "");
    assert_eq!(
        hidden(source, &p),
        ["[", "](https://docs.hibi.garden/)", "<", ">"]
    );
    let link = style_at(&p, 2);
    assert_eq!(link.color, Some(rgb(light().syntax_link)));
    assert_eq!(link.underline, Some(rgb(light().syntax_link)));
    assert!(p.hits.contains(&Hit {
        range: 1..5,
        action: Action::Url("https://docs.hibi.garden/".into())
    }));
    assert!(
        p.hits
            .iter()
            .any(|h| h.action == Action::Url("https://example.org".into()))
    );
    // A reference link isn't resolved yet: no destination to open, nothing hidden.
    assert!(
        style_at(&p, source.find("ref").unwrap())
            .underline
            .is_none()
    );
    let p = preview(source, "Hibi");
    assert_eq!(hidden(source, &p), [""; 0]);
}

#[test]
fn wikilinks_show_their_label_and_hide_the_rest() {
    let source = "See [[Reading list]] and [[Reading list|the books]].\n\nend";
    let p = preview(source, "");
    assert_eq!(hidden(source, &p), ["[[", "]]", "[[Reading list|", "]]"]);
    assert_eq!(
        style_at(&p, source.find("Reading").unwrap()).underline,
        Some(rgb(light().syntax_link))
    );
    assert_eq!(
        p.hits
            .iter()
            .map(|h| (&source[h.range.clone()], h.action.clone()))
            .collect::<Vec<_>>(),
        [
            ("Reading list", Action::Wiki("Reading list".into())),
            ("the books", Action::Wiki("Reading list".into())),
        ]
    );
    let p = preview(source, "See");
    assert_eq!(hidden(source, &p), [""; 0]);
}

#[test]
fn lists_draw_bullets_by_depth_and_number_items_in_order() {
    let source = "- a\n  - b\n    - c\n\n3. x\n1. y\n1. z\n\nend";
    let p = preview(source, "");
    assert_eq!(
        replaced(source, &p),
        [
            ("-", "•"),
            ("-", "◦"),
            ("-", "▪"),
            ("1.", "4."),
            ("1.", "5.")
        ]
    );
    // The line under the caret keeps its marker, muted.
    let p = preview(source, "- a");
    assert_eq!(
        replaced(source, &p),
        [("-", "◦"), ("-", "▪"), ("1.", "4."), ("1.", "5.")]
    );
    assert_eq!(style_at(&p, 0).color, Some(rgb(light().muted)));
}

#[test]
fn ordered_list_numbers_keep_their_size_and_position_under_the_caret() {
    let source = "1. first\n2. second\n1. third\n4. [ ] task\n\nend";
    let rest = preview(source, "end");
    let on_first = preview(source, "first");
    let on_third = preview(source, "third");
    let on_task = preview(source, "task");
    let first_at = source.find("1. first").unwrap();
    let third_at = source.find("1. third").unwrap();
    let task_at = source.find("4. [ ] task").unwrap();
    // Unrevealed numbers stay at body size; revealed numbers keep the same size and x offset.
    assert_eq!(style_at(&rest, first_at).size, None);
    let revealed = style_at(&on_first, first_at);
    assert_eq!(
        (revealed.size, revealed.weight, revealed.color),
        (Some(EM), Some(400.0), Some(rgb(light().muted)))
    );
    assert_eq!(
        on_first.indents[0].1.first_line_x,
        rest.indents[0].1.first_line_x
    );
    // A renumbered item reveals its raw number at body size (not 0.8em).
    assert_eq!(style_at(&on_third, third_at).size, Some(EM));
    // Numbered tasks follow the same rule and stay aligned when their number matches.
    assert_eq!(style_at(&on_task, task_at).size, Some(EM));
    assert_eq!(
        on_task.indents[3].1.first_line_x,
        rest.indents[3].1.first_line_x
    );
}

/// Rune reads every span style for every paragraph, so tasks must not add one each.
#[test]
fn tasks_add_no_span_styles() {
    let source = "- [ ] open\n".repeat(2_000);
    let p = preview(&source, "");
    assert_eq!(p.replacements.len(), 2_000);
    assert!(p.spacing.is_empty());
}

#[test]
fn tasks_become_checkboxes_that_toggle() {
    let source = "- [ ] open\n- [x] done\n\nend";
    let p = preview(source, "");
    assert_eq!(
        replaced(source, &p),
        [("[ ]", task::OPEN), ("[x]", task::DONE)]
    );
    // The bullet gives way to the box.
    assert_eq!(hidden(source, &p), ["- ", "- "]);
    assert_eq!(
        p.hits,
        [
            Hit {
                range: 2..5,
                action: Action::Toggle(2)
            },
            Hit {
                range: 13..16,
                action: Action::Toggle(13)
            },
        ]
    );
    assert_eq!(style_at(&p, 2).color, Some(rgb(light().muted)));
    assert_eq!(style_at(&p, 13).color, Some(rgb(light().accent)));
    // The box stays under the caret, and the bullet stays away.
    let p = preview(source, "open");
    assert_eq!(replaced(source, &p).len(), 2);
    assert_eq!(hidden(source, &p), ["- ", "- "]);
}

#[test]
fn quotes_have_a_bar_and_callouts_a_color() {
    let source = "> quoted\n> more\n\n> [!warning] Careful\n> text\n\nend";
    let p = preview(source, "");
    let quote = &p.fills[0];
    assert_eq!((quote.start, quote.end), (0, 15));
    assert_eq!(quote.left_bar.unwrap().0, 3.0);
    assert_eq!(style_at(&p, 2).color, Some(rgb(light().syntax_quote)));
    // The marks hide, and every line of the quote starts and wraps at the same place.
    assert_eq!(hidden(source, &p).iter().filter(|h| **h == "> ").count(), 4);
    assert!(
        p.indents
            .iter()
            .all(|(_, line)| (line.first_line_x, line.wrap_x) == (20.0, 20.0))
    );
    let callout = &p.fills[1];
    assert_eq!(callout.left_bar, Some((3.0, rgb(light().status_warning))));
    assert!(callout.bg.is_some_and(|bg| bg.a < 0.1));
    assert!(replaced(source, &p).contains(&("[!warning]", "Warning")));
    let title = style_at(&p, source.find("[!warning]").unwrap());
    assert_eq!(
        (title.weight, title.color),
        (Some(600.0), Some(rgb(light().status_warning)))
    );
    assert_eq!(
        style_at(&p, source.find("text").unwrap()).color,
        Some(rgb(light().ink))
    );
    let p = preview(source, "Careful");
    assert!(
        !replaced(source, &p)
            .iter()
            .any(|(from, _)| *from == "[!warning]")
    );
}

#[test]
fn fenced_code_is_mono_on_the_code_background_with_colored_tokens() {
    let source = "text\n\n```rust\nfn main() {\n    let s = \"hi\"; // c\n}\n```\n\nend";
    let p = preview(source, "end");
    assert_eq!(hidden(source, &p), ["```"]);
    let fill = &p.fills[0];
    assert_eq!(
        &source[fill.start as usize..fill.end as usize],
        "```rust\nfn main() {\n    let s = \"hi\"; // c\n}\n```"
    );
    assert_eq!(fill.bg, Some(rgb(light().code_background)));
    let plain = style_at(&p, source.find("main").unwrap() + 1);
    assert!(plain.mono);
    assert_eq!(plain.size, Some(16.0 * 0.85));
    assert_eq!(
        style_at(&p, source.find("fn").unwrap()).color,
        Some(rgb(light().syntax_keyword))
    );
    assert_eq!(
        style_at(&p, source.find("\"hi\"").unwrap() + 1).color,
        Some(rgb(light().syntax_string))
    );
    assert_eq!(
        style_at(&p, source.find("// c").unwrap()).color,
        Some(rgb(light().syntax_comment))
    );
    // Editing reveals both fences inside the same padded surface.
    let p = preview(source, "let s");
    assert!(!hidden(source, &p).contains(&"```"));
    assert_eq!(p.fills[0].start as usize, source.find("```rust").unwrap());
    assert_eq!(
        style_at(&p, source.find("```rust").unwrap()).color,
        Some(rgb(light().muted))
    );
}

#[test]
fn code_without_a_known_language_stays_plain_and_indented_code_is_a_block() {
    let source = "```\nplain\n```\n\n    indented\n\nend";
    let p = preview(source, "");
    assert_eq!(
        style_at(&p, source.find("plain").unwrap()).color,
        Some(rgb(light().code_ink))
    );
    assert_eq!(p.fills.len(), 2);
}

#[test]
fn rules_hide_their_text_and_draw_a_line_through_it() {
    let source = "above\n\n---\n\nbelow";
    let p = preview(source, "below");
    assert!(hidden(source, &p).contains(&"---"));
    let rule = p.gaps.iter().find(|g| g.rule.is_some()).unwrap();
    assert_eq!(rule.at, source.find("---").unwrap() + 3);
    // It is drawn through the line the `---` keeps.
    assert_eq!((rule.rule, rule.height), (Some(-14.0), 1.0));
    let p = preview(source, "---");
    assert!(!hidden(source, &p).contains(&"---"));
}

#[test]
fn blank_lines_are_lines_and_margins_only_add_what_they_lack() {
    let source = "# Title\nPara one.\n\nPara two.\n\n- a\n- b\n\n# Next\n\n\nend";
    let p = preview(source, "end");
    let gap = |at: &str| {
        let at = source.find(at).unwrap() + at.len();
        p.gaps.iter().find(|g| g.at == at).map(|g| g.height)
    };
    // The heading's 0.6em margin (18) against the paragraph's 0, less the extra leading below.
    let leading = 30.0 * (1.75 - 1.3) / 2.0;
    assert_eq!(gap("Title"), Some(18.0 - leading));
    assert_eq!(gap("Para one."), None);
    assert_eq!(gap("- a"), Some(4.8));
    // A larger margin makes up the rest over the blank line.
    let before = gap("- b").unwrap();
    assert!((before - (42.0 - leading - 28.0)).abs() < 0.01);
    assert_eq!(gap("Next"), None);
    assert!(!hidden(source, &p).contains(&"\n"));
}

#[test]
fn nodes_without_a_preview_leave_the_text_alone() {
    let source = "| a | b |\n|---|---|\n| 1 | 2 |\n\n![img](a.png)\n\n<div>x</div>";
    let p = preview(source, "");
    assert!(p.replacements.is_empty());
    assert!(p.fills.is_empty());
}

#[test]
fn numbered_tasks_keep_their_number_and_start_further_in() {
    let source = "1. [ ] first\n\nend";
    let p = preview(source, "");
    assert_eq!(replaced(source, &p), [("[ ]", task::OPEN)]);
    assert_eq!(hidden(source, &p), [""; 0]);
    assert_eq!(p.indents[0].1.wrap_x, 1.5 * EM + task::width());
    assert!(p.indents[0].1.first_line_x > 0.0);
}

#[test]
fn long_and_nested_ordered_lists_are_numbered_in_order() {
    // Every item says 7, so each but the first draws the number it stands at.
    let source = "7. item\n".repeat(5_000) + "\nend";
    let p = preview(&source, "end");
    let numbers: Vec<_> = replaced(&source, &p).into_iter().map(|r| r.1).collect();
    assert_eq!(numbers.len(), 4_999);
    assert!(
        numbers
            .iter()
            .enumerate()
            .all(|(i, n)| *n == format!("{}.", i + 8))
    );
    // A list inside another counts by itself, and the outer one carries on after it.
    let source = "3. a\n   9. b\n   9. c\n3. d\n\nend";
    let p = preview(source, "end");
    let numbers: Vec<_> = replaced(source, &p).into_iter().map(|r| r.1).collect();
    assert_eq!(numbers, ["10.", "4."]);
}

#[test]
fn every_level_of_a_deep_quote_hides_its_own_marks() {
    let depth = 50;
    let line = |k: usize| format!("{} level {k}\n", ">".repeat(k));
    let source = (1..=depth).map(line).collect::<String>() + "\nend";
    let p = preview(&source, "end");
    // Each `>` is hidden once, by the quote it belongs to, with the space after the last one.
    let marks = p
        .concealed
        .iter()
        .filter(|r| source[(*r).clone()].starts_with('>'))
        .count();
    assert_eq!(marks, depth * (depth + 1) / 2);
    let mut ranges = p.concealed.clone();
    ranges.sort_by_key(|r| r.start);
    assert!(ranges.windows(2).all(|pair| pair[0].end <= pair[1].start));
}

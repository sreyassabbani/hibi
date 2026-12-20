//! Ex substitutions scoped to a line, a range, or the entire buffer.
use std::ops::Range;

use regex::{Captures, RegexBuilder};
use rune::TextEdit;

use crate::editing;

const MAX_OUTPUT: usize = 16 * 1024 * 1024;

fn parts(command: &str) -> Option<(&str, char, &str)> {
    let (address, tail) = command.split_once('s')?;
    let delimiter = tail.chars().next()?;
    matches!(delimiter, '/' | '#' | '@' | ':').then(|| (address, delimiter, &tail[1..]))
}

pub fn recognizes(command: &str) -> bool {
    parts(command).is_some()
}

fn field(tail: &str, delimiter: char) -> (String, Option<&str>) {
    let mut field = String::new();
    let mut chars = tail.char_indices();
    while let Some((offset, ch)) = chars.next() {
        if ch == delimiter {
            return (field, Some(&tail[offset + 1..]));
        }
        if ch == '\\'
            && let Some((_, escaped)) = chars.next()
        {
            if escaped != delimiter {
                field.push('\\');
            }
            field.push(escaped);
        } else {
            field.push(ch);
        }
    }
    (field, None)
}

fn range(edit: &TextEdit, address: &str, visual: bool) -> Option<Range<usize>> {
    let source = &edit.text;
    let current = editing::line_at(source, edit.focus);
    match address {
        "" | "." => Some(current),
        "%" => Some(0..source.len()),
        "'<,'>" if visual => {
            let selected = editing::selection(edit);
            let last = crate::modes::previous(source, selected.end).max(selected.start);
            Some(editing::line_at(source, selected.start).start..editing::line_at(source, last).end)
        }
        _ => {
            let at = |address: &str| match address {
                "." => Some(current.start),
                "$" => Some(editing::line_at(source, source.len()).start),
                entered => {
                    let line = entered.parse::<usize>().ok()?.checked_sub(1)?;
                    std::iter::once(0)
                        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
                        .nth(line)
                }
            };
            let (first, last) = address.split_once(',').unwrap_or((address, address));
            let (first, last) = (at(first)?, at(last)?);
            (first <= last).then(|| first..editing::line_at(source, last).end)
        }
    }
}

fn append(output: &mut String, text: &str) -> Result<(), String> {
    if text.len() > MAX_OUTPUT.saturating_sub(output.len()) {
        return Err("The substitution would produce more than 16 MiB of text.".into());
    }
    output.push_str(text);
    Ok(())
}

fn replacement(output: &mut String, value: &str, captures: &Captures<'_>) -> Result<(), String> {
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        let literal = match ch {
            '&' => {
                append(output, &captures[0])?;
                continue;
            }
            '\\' => match chars.next() {
                Some(digit @ '0'..='9') => {
                    if let Some(part) = captures.get(digit as usize - '0' as usize) {
                        append(output, part.as_str())?;
                    }
                    continue;
                }
                Some('r' | 'n') => '\n',
                Some('t') => '\t',
                Some(other) => other,
                None => '\\',
            },
            other => other,
        };
        append(output, literal.encode_utf8(&mut [0; 4]))?;
    }
    Ok(())
}

pub fn apply(edit: &mut TextEdit, command: &str, visual: bool) -> Result<(), String> {
    let (address, delimiter, tail) = parts(command).unwrap();
    let span = range(edit, address, visual).ok_or("Invalid substitution line range.")?;
    let (pattern, Some(tail)) = field(tail, delimiter) else {
        return Err("Use :s/pattern/replacement/flags.".into());
    };
    if pattern.is_empty() || pattern.len() > 4096 {
        return Err("Enter a substitution pattern of 1 to 4096 bytes.".into());
    }
    let (value, flags) = field(tail, delimiter);
    let flags = flags.unwrap_or("").trim();
    if flags.chars().any(|c| !matches!(c, 'g' | 'i' | 'I')) {
        return Err("Substitution supports g, i and I flags.".into());
    }
    let insensitive = flags.chars().rev().find(|c| matches!(c, 'i' | 'I')) == Some('i');
    let pattern = RegexBuilder::new(&pattern)
        .case_insensitive(insensitive)
        .size_limit(256 * 1024)
        .build()
        .map_err(|err| format!("Invalid substitution pattern. {err}"))?;
    let global = flags.contains('g');
    let source = &edit.text[span.clone()];
    let mut output = String::new();
    let mut matched = false;
    // Match against each line separately. Preserve the file's existing line endings.
    for chunk in source
        .split_inclusive('\n')
        .chain((source.is_empty() || source.ends_with('\n')).then_some(""))
    {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut cursor = 0;
        for captures in pattern.captures_iter(line) {
            let at = captures.get(0).unwrap().range();
            append(&mut output, &line[cursor..at.start])?;
            replacement(&mut output, &value, &captures)?;
            cursor = at.end;
            matched = true;
            if !global {
                break;
            }
        }
        append(&mut output, &chunk[cursor..])?;
    }
    if !matched {
        return Err("Pattern not found.".into());
    }
    if source != output {
        edit.break_history_group();
        editing::replace(edit, span.clone(), &output);
        edit.set_caret(span.start);
        edit.break_history_group();
    }
    Ok(())
}

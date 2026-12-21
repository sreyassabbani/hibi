//! Days by name: what `yesterday`, `last fri` or `two weeks ago` can mean.
//!
//! `dateoxide` reads whole phrases. It can't finish a half-typed one, so the common phrases are
//! listed here and matched by how they start.

use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate};
use dateoxide_core::settings::Settings;

use super::{Date, WEEKDAYS, days};

const PHRASES: [&str; 6] = [
    "day before yesterday",
    "day after tomorrow",
    "last week",
    "next week",
    "last month",
    "next month",
];
const COUNTS: [&str; 16] = [
    "a",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "a couple of",
    "couple of",
    "a few",
];
const UNITS: [&str; 4] = ["day", "week", "month", "year"];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
/// The other words a phrase can be made of. Anything else is prose, or a time of day.
const WORDS: [&str; 22] = [
    "today",
    "yesterday",
    "tomorrow",
    "before",
    "after",
    "ago",
    "from",
    "now",
    "last",
    "past",
    "previous",
    "next",
    "this",
    "in",
    "on",
    "of",
    "the",
    "couple",
    "few",
    "an",
    "and",
    "hence",
];

/// The longest phrase worth reading.
pub const LONGEST: usize = 32;

/// The days `query` names or starts to name, each with its phrase, likeliest first.
pub fn named_days(query: &str, today: Date) -> Vec<(String, Date)> {
    complete_days(query, today, false)
}

/// Quick Open offers both directions for an unfinished relative date.
pub fn quick_open_days(query: &str, today: Date) -> Vec<(String, Date)> {
    let query = query.trim_end();
    let mut found = complete_days(query, today, true);
    // The editor describes numeric dates by weekday. In Quick Open they are already resolved.
    if query.ends_with(|c: char| c.is_ascii_digit())
        && query
            .bytes()
            .all(|b| b.is_ascii_digit() || b"./-".contains(&b))
        && let [(name, _)] = found.as_mut_slice()
    {
        *name = query.to_owned();
    }
    found
}

fn complete_days(query: &str, today: Date, offer_future: bool) -> Vec<(String, Date)> {
    let lower = query.to_ascii_lowercase();
    let mut found: Vec<(String, Date)> = days(&lower, today)
        .into_iter()
        .map(|(word, date)| (word.to_owned(), date))
        .collect();
    if lower.is_empty() || lower.len() > LONGEST || lower.starts_with(' ') {
        return found;
    }
    let mut add = |phrase: &str| {
        if phrase.starts_with(&lower)
            && let Some(date) = read(phrase, today)
        {
            found.push((capitalized(phrase), date));
        }
    };
    for phrase in PHRASES {
        add(phrase);
        // Plenty else starts with `the`.
        if lower.len() > 4 {
            add(&format!("the {phrase}"));
        }
    }
    for (weekday, _) in WEEKDAYS {
        for which in ["last", "next"] {
            add(&format!("{which} {}", weekday.to_ascii_lowercase()));
        }
    }
    let (first, _) = lower.split_once(' ').unwrap_or((&lower, ""));
    let digits = first.len() <= 3 && first.parse::<u16>().is_ok_and(|n| n > 0);
    let counts = COUNTS.into_iter().chain(digits.then_some(first));
    for count in counts.filter(|count| lower.starts_with(count) || count.starts_with(&lower)) {
        let plural = if matches!(count, "a" | "one" | "1") {
            ""
        } else {
            "s"
        };
        for unit in UNITS {
            add(&format!("{count} {unit}{plural} ago"));
            if offer_future {
                add(&format!("{count} {unit}{plural} from now"));
            }
        }
    }
    if found.is_empty()
        && !lower.ends_with(' ')
        && is_phrase(&lower)
        && let Some(date) = read(&lower, today)
    {
        found.push((capitalized(&lower), date));
    }
    found
}

/// Whether `text` is made of date words only, and says enough to mean one day.
fn is_phrase(text: &str) -> bool {
    let abbreviates = |word: &str, full: &str| word.len() >= 3 && full.starts_with(word);
    let (mut number, mut month, mut other) = (false, false, false);
    let mut count = 0;
    for word in text.split([' ', ',']).filter(|word| !word.is_empty()) {
        count += 1;
        let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let suffix = &word[digits.len()..];
        if !digits.is_empty() {
            if digits.len() > 4
                || !digits.bytes().all(|b| b.is_ascii_digit())
                || !matches!(suffix, "" | "st" | "nd" | "rd" | "th")
            {
                return false;
            }
            number = true;
        } else if MONTHS.iter().any(|full| abbreviates(word, full)) || word == "sept" {
            month = true;
        } else if WEEKDAYS
            .iter()
            .any(|(full, _)| abbreviates(word, &full.to_ascii_lowercase()))
            || UNITS.contains(&word.trim_end_matches('s'))
            || COUNTS.contains(&word)
            || WORDS.contains(&word)
        {
            other = true;
        } else {
            return false;
        }
    }
    // A month alone, or a number alone, is more likely something else.
    count > 1 && if month { number } else { other }
}

fn read(phrase: &str, today: Date) -> Option<Date> {
    static ENGLISH: OnceLock<Settings> = OnceLock::new();
    let english = ENGLISH.get_or_init(|| Settings {
        languages: Some(vec!["en".into()]),
        ..Settings::default()
    });
    // It knows `the last week` as a range, and reads the rest the same without the article.
    let phrase = phrase.strip_prefix("the ").unwrap_or(phrase);
    let base = NaiveDate::from_ymd_opt(
        today.year().into(),
        today.month().unsigned_abs().into(),
        today.day().unsigned_abs().into(),
    )?
    .and_hms_opt(12, 0, 0)?;
    let settings = Settings {
        relative_base: Some(base),
        ..english.clone()
    };
    let day = dateoxide_core::parse_with_settings(phrase, &settings)?
        .naive_local()
        .date();
    Date::new(
        day.year().try_into().ok()?,
        day.month().try_into().ok()?,
        day.day().try_into().ok()?,
    )
    .ok()
}

fn capitalized(phrase: &str) -> String {
    let mut chars = phrase.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Sunday.
    const TODAY: Date = Date::constant(2026, 12, 20);

    fn first(query: &str) -> Option<String> {
        let found = named_days(query, TODAY);
        found.first().map(|(_, date)| date.to_string())
    }

    #[test]
    fn whole_phrases_name_a_day() {
        for (phrase, date) in [
            ("today", "2026-12-20"),
            ("Yesterday", "2026-12-19"),
            ("day before yesterday", "2026-12-18"),
            ("the day before yesterday", "2026-12-18"),
            ("day after tomorrow", "2026-12-22"),
            ("two weeks ago", "2026-12-06"),
            ("2 weeks ago", "2026-12-06"),
            ("a week ago", "2026-12-13"),
            ("10 days ago", "2026-12-10"),
            ("a couple of days ago", "2026-12-18"),
            ("a month ago", "2026-11-20"),
            ("last week", "2026-12-13"),
            ("friday", "2026-12-18"),
            ("last friday", "2026-12-18"),
            ("next monday", "2026-12-21"),
            ("in 3 days", "2026-12-23"),
            ("3 days from now", "2026-12-23"),
            ("dec 14", "2026-12-14"),
            ("14 december", "2026-12-14"),
            ("December 14th", "2026-12-14"),
            ("dec 14, 2025", "2025-12-14"),
            ("12.14", "2026-12-14"),
        ] {
            assert_eq!(first(phrase).as_deref(), Some(date), "{phrase}");
        }
    }

    #[test]
    fn half_typed_phrases_are_finished() {
        let names = |query: &str| -> Vec<String> {
            let found = named_days(query, TODAY);
            found.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names("day be"), ["Day before yesterday"]);
        assert_eq!(names("two w"), ["Two weeks ago"]);
        assert_eq!(names("last f"), ["Last friday"]);
        assert_eq!(names("last "), names("last"));
        assert_eq!(names("3 ")[..2], ["3 days ago", "3 weeks ago"]);
        assert_eq!(names(""), ["Today", "Yesterday", "Tomorrow"]);
    }

    #[test]
    fn prose_names_no_day() {
        for text in [
            "today ",
            "friday then",
            "notes",
            "may",
            "march",
            "march of progress",
            "sat prep",
            "second brain",
            "self",
            "2 pm",
            "3 notes",
            "two pointers",
            "at 10:30",
            "the",
            "of",
            "2026",
            "9999 years ago",
            " today",
            "last friday i went",
        ] {
            assert_eq!(first(text), None, "{text}");
        }
    }

    #[test]
    fn nothing_typed_can_break_it() {
        let words = [
            "last",
            "next",
            "999",
            "0",
            "31",
            "feb",
            "two",
            "weeks",
            "ago",
            "é",
            "🌿",
            "in",
            " ",
            "-",
            ".",
            "/",
            "yesterday",
            "before",
            "99999999999",
            "year",
            "th",
        ];
        for i in 0..words.len().pow(3) {
            let pick = |n: usize| words[i / n % words.len()];
            let text = format!(
                "{} {} {}",
                pick(1),
                pick(words.len()),
                pick(words.len().pow(2))
            );
            let _ = named_days(&text, TODAY);
        }
    }
}

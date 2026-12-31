use crate::config::DictionaryEntry;

const ZWNJ: char = '\u{200C}';

/// Common Persian plural suffixes attached via ZWNJ when preceded by a standalone noun.
const PLURAL_SUFFIXES: &[&str] = &[
    "هایشان", "هایتان", "هایمان", "هاشان", "هاتان", "هامان", "هایی", "های", "هاش", "هات", "هام",
    "ها",
];

fn is_persian_letter(c: char) -> bool {
    matches!(
        c,
        '\u{0621}'..='\u{063A}'
            | '\u{0641}'..='\u{064A}'
            | '\u{067E}'
            | '\u{0686}'
            | '\u{0698}'
            | '\u{06A9}'
            | '\u{06AF}'
            | '\u{06CC}'
    )
}

fn is_word_boundary(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(ch) => !ch.is_alphanumeric() && !is_persian_letter(ch) && ch != ZWNJ,
    }
}

/// Normalizes Arabic `ي`/`ك` -> Persian `ی`/`ک`, applies smart ZWNJ (`می‌`/`نمی‌` and
/// plural `‌ها`/`‌های`), cleans punctuation spacing, and applies custom word replacements.
pub fn process_text(
    input: &str,
    smart_normalizer: bool,
    dictionary: &[DictionaryEntry],
) -> String {
    if input.is_empty() {
        return String::new();
    }

    let mut text = if smart_normalizer {
        let unified = unify_persian_chars(input);
        let zwnj = normalize_zwnj(&unified);
        normalize_punctuation_spacing(&zwnj)
    } else {
        input.to_string()
    };

    if !dictionary.is_empty() {
        text = apply_dictionary(&text, dictionary);
    }

    text
}

/// Converts Arabic Kaf (`\u{0643}`) and Yeh (`\u{064A}`, `\u{0649}`) to standard Persian forms.
pub fn unify_persian_chars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '\u{064A}' | '\u{0649}' => out.push('\u{06CC}'), // ي / ى -> ی
            '\u{0643}' => out.push('\u{06A9}'),              // ك -> ک
            _ => out.push(c),
        }
    }
    out
}

/// Inserts ZWNJ (`\u{200C}`) for common Persian verb prefixes (`می `, `نمی `) and plural
/// suffixes (` ها`, ` های`, etc.) without breaking standalone words or punctuation.
pub fn normalize_zwnj(input: &str) -> String {
    let tokens: Vec<&str> = input.split(' ').collect();
    if tokens.len() <= 1 {
        return input.to_string();
    }

    let mut out = String::with_capacity(input.len() + 8);
    let mut i = 0;

    while i < tokens.len() {
        let cur = tokens[i];
        if cur.is_empty() {
            i += 1;
            continue;
        }

        if !out.is_empty() {
            out.push(' ');
        }

        // Prefix: "می <verb>" or "نمی <verb>" -> "می‌<verb>" / "نمی‌<verb>"
        if (cur == "می" || cur == "نمی") && i + 1 < tokens.len() {
            let next = tokens[i + 1];
            if let Some(first) = next.chars().next() {
                if is_persian_letter(first) {
                    out.push_str(cur);
                    out.push(ZWNJ);
                    out.push_str(next);
                    i += 2;
                    continue;
                }
            }
        }

        // Suffix: "<noun> ها" / "<noun> های" ... -> "<noun>‌ها" / "<noun>‌های"
        out.push_str(cur);
        while i + 1 < tokens.len() && is_attachable_plural(cur, tokens[i + 1]) {
            out.push(ZWNJ);
            out.push_str(tokens[i + 1]);
            i += 1;
        }

        i += 1;
    }

    out
}

fn is_attachable_plural(prev: &str, candidate: &str) -> bool {
    let Some(last_prev) = prev.chars().last() else {
        return false;
    };
    if !is_persian_letter(last_prev) {
        return false;
    }
    // Strip trailing punctuation if present (e.g., "ها،" or "ها.")
    let core = candidate.trim_end_matches(['.', '،', '؟', '!', '؛', ':', ',', '?', ';']);
    PLURAL_SUFFIXES.contains(&core)
}

/// Removes stray spaces before punctuation (`،`, `؟`, `.`, `:`, `؛`, `!`, `,`, `?`)
/// and ensures a single space after them when followed by a word character.
pub fn normalize_punctuation_spacing(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let chars: Vec<char> = input.chars().collect();
    let is_tight_punct = |c: char| matches!(c, '،' | '؟' | '.' | ':' | '؛' | '!' | ',' | '?');

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_tight_punct(c) {
            // Trim trailing spaces immediately before punctuation.
            while out.ends_with(' ') {
                out.pop();
            }
            out.push(c);
            // If next char exists and is not whitespace, closing quote/paren, another punct, or digit after dot/colon (e.g. 3.14 / 12:30):
            if let Some(&next) = chars.get(i + 1) {
                let keep_tight_num = (c == '.' || c == ':')
                    && next.is_ascii_digit()
                    && i > 0
                    && chars[i - 1].is_ascii_digit();
                if !next.is_whitespace()
                    && !is_tight_punct(next)
                    && !keep_tight_num
                    && !matches!(next, ')' | ']' | '»' | '"' | '\'')
                {
                    out.push(' ');
                }
            }
        } else {
            // Collapse multiple spaces cleanly.
            if c == ' ' && out.ends_with(' ') {
                i += 1;
                continue;
            }
            out.push(c);
        }
        i += 1;
    }

    out
}

/// Applies user-configured `from -> to` replacements respecting word boundaries.
pub fn apply_dictionary(input: &str, entries: &[DictionaryEntry]) -> String {
    let mut result = input.to_string();
    for entry in entries {
        let from_norm = unify_persian_chars(entry.from.trim());
        if from_norm.is_empty() {
            continue;
        }
        result = replace_whole_phrase(&result, &from_norm, &entry.to);
    }
    result
}

fn replace_whole_phrase(haystack: &str, needle: &str, replacement: &str) -> String {
    let hay_lower = haystack.to_lowercase();
    let needle_lower = needle.to_lowercase();
    if needle_lower.is_empty() || !hay_lower.contains(&needle_lower) {
        return haystack.to_string();
    }

    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;

    while let Some(rel) = hay_lower[cursor..].find(&needle_lower) {
        let start = cursor + rel;
        let end = start + needle_lower.len();
        if !haystack.is_char_boundary(start) || !haystack.is_char_boundary(end) {
            break;
        }

        let prev_char = haystack[..start].chars().next_back();
        let next_char = haystack[end..].chars().next();

        if is_word_boundary(prev_char) && is_word_boundary(next_char) {
            out.push_str(&haystack[cursor..start]);
            out.push_str(replacement);
            cursor = end;
        } else {
            let step = haystack[start..].chars().next().map_or(1, |c| c.len_utf8());
            out.push_str(&haystack[cursor..start + step]);
            cursor = start + step;
        }
    }
    out.push_str(&haystack[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_arabic_yeh_and_kaf() {
        assert_eq!(unify_persian_chars("كتاب يكى"), "کتاب یکی");
    }

    #[test]
    fn normalizes_mi_nemi_and_plural_zwnj() {
        assert_eq!(
            normalize_zwnj("من کتاب ها را می خوانم و نمی روم"),
            "من کتاب\u{200C}ها را می\u{200C}خوانم و نمی\u{200C}روم"
        );
        assert_eq!(
            normalize_zwnj("ایده های جدید."),
            "ایده\u{200C}های جدید."
        );
    }

    #[test]
    fn cleans_punctuation_spacing_and_preserves_decimals() {
        assert_eq!(
            normalize_punctuation_spacing("سلام ،خوبی ؟بله :ساعت 12:30 نسخه 2.5 ."),
            "سلام، خوبی؟ بله: ساعت 12:30 نسخه 2.5."
        );
    }

    #[test]
    fn applies_custom_dictionary_whole_word() {
        let dict = vec![DictionaryEntry {
            from: "والهالا".to_string(),
            to: "Valhalla".to_string(),
        }];
        assert_eq!(
            process_text("سلام والهالا ، پروژه والهالا خوب است .", true, &dict),
            "سلام Valhalla، پروژه Valhalla خوب است."
        );
    }
}

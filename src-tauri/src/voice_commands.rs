use crate::text_processor::unify_persian_chars;

const ZWNJ: char = '\u{200C}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceAction {
    NewLine,
    NewParagraph,
    DeleteLastWord,
    Undo,
    Period,
    Comma,
    QuestionMark,
    Colon,
    StopListening,
}

impl VoiceAction {
    pub fn id(self) -> &'static str {
        match self {
            VoiceAction::NewLine => "new_line",
            VoiceAction::NewParagraph => "new_paragraph",
            VoiceAction::DeleteLastWord => "delete_last_word",
            VoiceAction::Undo => "undo",
            VoiceAction::Period => "period",
            VoiceAction::Comma => "comma",
            VoiceAction::QuestionMark => "question_mark",
            VoiceAction::Colon => "colon",
            VoiceAction::StopListening => "stop_listening",
        }
    }

    pub fn text_output(self, english_mode: bool) -> Option<&'static str> {
        match self {
            VoiceAction::Period => Some("."),
            VoiceAction::Comma => Some(if english_mode { "," } else { "،" }),
            VoiceAction::QuestionMark => Some(if english_mode { "?" } else { "؟" }),
            VoiceAction::Colon => Some(":"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand {
    pub prefix_text: String,
    pub action: VoiceAction,
}

/// Compact keys have ALL spaces, ZWNJ (`\u{200C}`), and punctuation stripped so variants
/// like `"پاک کن"`, `"پاک‌کن"`, and `"پاککن"` match identically.
const FA_COMMANDS: &[(&str, VoiceAction, bool)] = &[
    // Delete Last Word
    ("کلمهقبلیروپاککن", VoiceAction::DeleteLastWord, false),
    ("کلمهقبلیراپاککن", VoiceAction::DeleteLastWord, false),
    ("کلمهقبلیروپاک", VoiceAction::DeleteLastWord, false),
    ("پاکشکن", VoiceAction::DeleteLastWord, false),
    ("پاککن", VoiceAction::DeleteLastWord, false),
    ("حذفکن", VoiceAction::DeleteLastWord, false),
    ("حذف", VoiceAction::DeleteLastWord, false),
    // New Paragraph / Line
    ("پاراگرافجدید", VoiceAction::NewParagraph, false),
    ("بروخطبعد", VoiceAction::NewLine, false),
    ("خطجدید", VoiceAction::NewLine, false),
    ("اینتر", VoiceAction::NewLine, false),
    // Undo
    ("برگردون", VoiceAction::Undo, false),
    ("آندو", VoiceAction::Undo, false),
    // Punctuation
    ("علامتسوال", VoiceAction::QuestionMark, false),
    ("علامتسؤال", VoiceAction::QuestionMark, false),
    ("دونقطه", VoiceAction::Colon, false),
    ("ویرگول", VoiceAction::Comma, false),
    ("کاما", VoiceAction::Comma, false),
    ("نقطه", VoiceAction::Period, false),
    // Optional Stop Command
    ("توقفشنیدار", VoiceAction::StopListening, true),
    ("پایانتایپ", VoiceAction::StopListening, true),
];

const EN_COMMANDS: &[(&str, VoiceAction, bool)] = &[
    ("deletelastword", VoiceAction::DeleteLastWord, false),
    ("deletethat", VoiceAction::DeleteLastWord, false),
    ("scratchthat", VoiceAction::DeleteLastWord, false),
    ("backspace", VoiceAction::DeleteLastWord, false),
    ("delete", VoiceAction::DeleteLastWord, false),
    ("newparagraph", VoiceAction::NewParagraph, false),
    ("questionmark", VoiceAction::QuestionMark, false),
    ("newline", VoiceAction::NewLine, false),
    ("period", VoiceAction::Period, false),
    ("comma", VoiceAction::Comma, false),
    ("colon", VoiceAction::Colon, false),
    ("undo", VoiceAction::Undo, false),
];

fn is_cmd_punct(c: char) -> bool {
    matches!(
        c,
        '.' | '،' | ',' | '؟' | '?' | '!' | ':' | '؛' | ';' | '…' | '"' | '\'' | '«' | '»'
    )
}

fn is_ignored_in_key(c: char) -> bool {
    c.is_whitespace() || c == ZWNJ || is_cmd_punct(c)
}

/// Tokenizes a string into `(start_byte, end_byte, compact_char)` chunks (skipping whitespace,
/// ZWNJ, and punctuation) while keeping exact word-start byte offsets so we never accidentally
/// match inside the middle of a longer word (anti-misfire!).
fn compact_tail_match(trimmed: &str, compact_key: &str, english_mode: bool) -> Option<usize> {
    let key_chars: Vec<char> = compact_key.chars().collect();
    if key_chars.is_empty() {
        return None;
    }

    let orig_chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut oi = orig_chars.len();
    let mut ki = key_chars.len();

    while ki > 0 {
        // Skip whitespace / ZWNJ / punctuation between characters inside the candidate phrase.
        while oi > 0 && is_ignored_in_key(orig_chars[oi - 1].1) {
            oi -= 1;
        }
        if oi == 0 {
            return None;
        }
        let (_idx, ch) = orig_chars[oi - 1];
        let norm_ch = if english_mode {
            ch.to_ascii_lowercase()
        } else {
            ch.to_lowercase().next().unwrap_or(ch)
        };
        if norm_ch != key_chars[ki - 1] {
            return None;
        }
        oi -= 1;
        ki -= 1;
    }

    let match_start = orig_chars[oi].0;
    // Anti-misfire boundary check: match must start at string start or right after whitespace/punctuation.
    if match_start == 0 {
        return Some(0);
    }
    let prev = trimmed[..match_start].chars().next_back()?;
    if prev.is_whitespace() || is_cmd_punct(prev) {
        Some(match_start)
    } else {
        None
    }
}

/// Anti-misfire parser: detects a spoken command ONLY as a standalone committed phrase OR
/// cleanly at the tail of a committed segment, insensitive to spaces, ZWNJ (`\u{200C}`),
/// and surrounding punctuation.
pub fn parse_trailing_command(
    raw_commit: &str,
    allow_stop_command: bool,
    english_mode: bool,
) -> Option<ParsedCommand> {
    let source = if english_mode {
        raw_commit.to_string()
    } else {
        unify_persian_chars(raw_commit)
    };
    let trimmed = source
        .trim()
        .trim_matches(|c: char| is_cmd_punct(c) || c.is_whitespace());
    if trimmed.is_empty() {
        return None;
    }

    let table_iter = if english_mode {
        EN_COMMANDS.iter().chain([].iter())
    } else {
        FA_COMMANDS.iter().chain(EN_COMMANDS.iter())
    };

    for &(compact_key, action, needs_stop) in table_iter {
        if needs_stop && !allow_stop_command {
            continue;
        }
        if let Some(match_start) = compact_tail_match(trimmed, compact_key, english_mode) {
            let prefix = trimmed[..match_start]
                .trim_end()
                .trim_end_matches(['،', ',', '؛'])
                .trim_end()
                .to_string();
            return Some(ParsedCommand {
                prefix_text: prefix,
                action,
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_variants_with_and_without_zwnj() {
        for phrase in [
            "پاک کن",
            "پاک کن.",
            "پاک‌کن",
            "پاککن!",
            "پاکش کن",
            "کلمه قبلی رو پاک کن.",
            "کلمه قبلی را پاک کن",
            "حذف کن",
            "delete",
            "Delete that.",
            "delete last word",
            "backspace",
            "scratch that",
        ] {
            let en = phrase.is_ascii();
            assert_eq!(
                parse_trailing_command(phrase, false, en),
                Some(ParsedCommand {
                    prefix_text: String::new(),
                    action: VoiceAction::DeleteLastWord
                }),
                "failed for {phrase:?}"
            );
        }
    }

    #[test]
    fn newline_and_paragraph_zwnj_variants() {
        assert_eq!(
            parse_trailing_command("خط‌جدید.", false, false),
            Some(ParsedCommand {
                prefix_text: String::new(),
                action: VoiceAction::NewLine
            })
        );
        assert_eq!(
            parse_trailing_command("پاراگراف‌جدید!", false, false),
            Some(ParsedCommand {
                prefix_text: String::new(),
                action: VoiceAction::NewParagraph
            })
        );
    }

    #[test]
    fn trailing_command_strips_command_phrase_only() {
        assert_eq!(
            parse_trailing_command("سلام دنیا، پاک‌کن.", false, false),
            Some(ParsedCommand {
                prefix_text: "سلام دنیا".to_string(),
                action: VoiceAction::DeleteLastWord
            })
        );
        assert_eq!(
            parse_trailing_command("سلام دنیا، علامت سوال.", false, false),
            Some(ParsedCommand {
                prefix_text: "سلام دنیا".to_string(),
                action: VoiceAction::QuestionMark
            })
        );
        assert_eq!(
            parse_trailing_command("This is great period", false, true),
            Some(ParsedCommand {
                prefix_text: "This is great".to_string(),
                action: VoiceAction::Period
            })
        );
    }

    #[test]
    fn anti_misfire_ignores_mid_sentence_or_substring() {
        assert_eq!(parse_trailing_command("او به نقطه نظر جدیدی رسید.", false, false), None);
        assert_eq!(parse_trailing_command("من یک کاما گذاشتم و رفتم.", false, false), None);
        assert_eq!(parse_trailing_command("توقف شنیدار.", false, false), None);
        assert_eq!(
            parse_trailing_command("توقف شنیدار.", true, false),
            Some(ParsedCommand {
                prefix_text: String::new(),
                action: VoiceAction::StopListening
            })
        );
    }
}

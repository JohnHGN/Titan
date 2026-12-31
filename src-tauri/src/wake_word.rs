use std::collections::VecDeque;

/// 2.0-second rolling PCM ring buffer at 16 kHz mono f32 (~128 KB RAM).
pub const WAKE_RING_CAPACITY: usize = 32_000;

pub struct PcmRingBuffer {
    buf: VecDeque<f32>,
    cap: usize,
}

impl PcmRingBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            buf: VecDeque::with_capacity(cap),
            cap: cap.max(1),
        }
    }

    pub fn push_slice(&mut self, samples: &[f32]) {
        for &s in samples {
            if self.buf.len() >= self.cap {
                self.buf.pop_front();
            }
            self.buf.push_back(s);
        }
    }

    /// Returns up to the most recent `max_samples` samples in chronological order.
    pub fn tail(&self, max_samples: usize) -> Vec<f32> {
        let len = self.buf.len();
        let take = len.min(max_samples);
        let skip = len - take;
        self.buf.iter().skip(skip).copied().collect()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeMatch {
    /// Any words spoken immediately after the wake word in the same breath (wake word stripped).
    pub remainder: String,
}

fn is_punct_or_diacritic(c: char) -> bool {
    matches!(
        c,
        '.' | '،'
            | ','
            | '؟'
            | '?'
            | '!'
            | ':'
            | '؛'
            | ';'
            | '\''
            | '"'
            | '«'
            | '»'
            | '('
            | ')'
            | '['
            | ']'
            | '-'
            | '_'
            | '\u{200C}' // ZWNJ
            | '\u{200D}' // ZWJ
            | '\u{064B}'..='\u{065F}' // Arabic tashkeel
            | '\u{0670}'
    )
}

/// Normalizes a single word token (Arabic yeh/kaf, lowercase ASCII, strip punct/ZWNJ).
pub fn normalize_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if is_punct_or_diacritic(c) || c.is_whitespace() {
            continue;
        }
        let mapped = match c {
            'ي' | 'ى' | 'ئ' => 'ی',
            'ك' => 'ک',
            'ة' => 'ه',
            'أ' | 'إ' | 'آ' => 'ا',
            _ => c,
        };
        for lc in mapped.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn is_prefix_greeting(tok: &str) -> bool {
    matches!(tok, "هی" | "اهای" | "سلام" | "hey" | "hi" | "ok" | "okay")
}

fn is_single_wake_token(tok: &str) -> bool {
    matches!(
        tok,
        "تایتان" | "تیتان" | "تایتن" | "titan" | "taytan" | "titen" | "titaan"
    )
}

/// Matches natural Persian & English ASR variants of `"تایتان"` / `"Titan"` at the start
/// of a short utterance (optionally preceded by `هی`/`آهای`/`سلام`/`hey`/`hi`/`ok`),
/// stripping the wake phrase completely so it is NEVER typed into the target text box.
///
/// Examples:
/// - `"تایتان"` -> `Some(WakeMatch { remainder: "" })`
/// - `"تایتان سلام چطوری"` -> `Some(WakeMatch { remainder: "سلام چطوری" })`
/// - `"تای تان!"` -> `Some(WakeMatch { remainder: "" })`
/// - `"Hey Titan, hello world"` -> `Some(WakeMatch { remainder: "hello world" })`
/// - `"سلام چطوری"` -> `None`
pub fn match_wake_word(raw: &str) -> Option<WakeMatch> {
    let orig_tokens: Vec<&str> = raw.split_whitespace().collect();
    if orig_tokens.is_empty() {
        return None;
    }

    let norm: Vec<String> = orig_tokens.iter().map(|t| normalize_token(t)).collect();

    // Find optional leading greeting + wake token(s) within the first 3 words.
    let mut start_idx = 0usize;
    if norm[0].is_empty() {
        return None;
    }
    if is_prefix_greeting(&norm[0]) && norm.len() >= 2 {
        start_idx = 1;
    }

    let mut consumed_end: Option<usize> = None;

    // 1) Single-word match: تایتان / تیتان / تایتن / titan
    if start_idx < norm.len() && is_single_wake_token(&norm[start_idx]) {
        consumed_end = Some(start_idx + 1);
    }

    // 2) Split two-word ASR variant: "تای تان" / "تی تان" / "تای تن"
    if consumed_end.is_none() && start_idx + 1 < norm.len() {
        let pair = format!("{}{}", norm[start_idx], norm[start_idx + 1]);
        if is_single_wake_token(&pair) {
            consumed_end = Some(start_idx + 2);
        }
    }

    // 3) Merged greeting+wake token (e.g., "هیتایتان", "آهایتایتان", "سلامتایتان")
    if consumed_end.is_none() {
        let compact = norm[0].as_str();
        if matches!(
            compact,
            "هیتایتان" | "اهایتایتان" | "سلامتایتان" | "heytitan" | "hititan" | "oktitan"
        ) {
            consumed_end = Some(1);
        }
    }

    let end = consumed_end?;

    // Build clean remainder from original tokens AFTER the wake phrase, trimming leading punctuation.
    let rem_raw = orig_tokens[end..].join(" ");
    let remainder = rem_raw
        .trim_start_matches(|c: char| is_punct_or_diacritic(c) || c.is_whitespace())
        .trim()
        .to_string();

    Some(WakeMatch { remainder })
}

#[cfg(test)]
mod tests {
    use super::{match_wake_word, PcmRingBuffer, WakeMatch};

    #[test]
    fn persian_wake_variants_match_cleanly() {
        assert_eq!(
            match_wake_word("تایتان"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("تیتان!"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("تای تان،"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("تایتن"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("هی تایتان"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("آهای تایتان"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
        assert_eq!(
            match_wake_word("سلام تایتان،"),
            Some(WakeMatch {
                remainder: "".into()
            })
        );
    }

    #[test]
    fn strips_wake_word_and_preserves_trailing_dictation() {
        assert_eq!(
            match_wake_word("تایتان سلام چطوری"),
            Some(WakeMatch {
                remainder: "سلام چطوری".into()
            })
        );
        assert_eq!(
            match_wake_word("تای‌تان، امروز هوا خوبه."),
            Some(WakeMatch {
                remainder: "امروز هوا خوبه.".into()
            })
        );
        assert_eq!(
            match_wake_word("Hey Titan, open a new note"),
            Some(WakeMatch {
                remainder: "open a new note".into()
            })
        );
        assert_eq!(
            match_wake_word("ok titan hello world"),
            Some(WakeMatch {
                remainder: "hello world".into()
            })
        );
    }

    #[test]
    fn rejects_non_wake_speech() {
        assert_eq!(match_wake_word("سلام چطوری"), None);
        assert_eq!(match_wake_word("hello world"), None);
        assert_eq!(match_wake_word("این متن درباره تایتان نیست"), None);
        assert_eq!(match_wake_word(""), None);
    }

    #[test]
    fn ring_buffer_keeps_recent_samples() {
        let mut rb = PcmRingBuffer::new(5);
        rb.push_slice(&[1.0, 2.0, 3.0]);
        rb.push_slice(&[4.0, 5.0, 6.0, 7.0]);
        assert_eq!(rb.tail(10), vec![3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(rb.tail(2), vec![6.0, 7.0]);
    }
}

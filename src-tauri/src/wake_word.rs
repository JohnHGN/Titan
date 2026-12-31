use std::collections::VecDeque;

/// 2.0-second rolling PCM ring buffer at 16 kHz mono f32 (~128 KB RAM).
pub const WAKE_RING_CAPACITY: usize = 32_000;
/// Hard ceiling on accumulated wake speech buffer (3.0 s @ 16 kHz) so continuous noise never leaks RAM.
pub const WAKE_HARD_CAP_SAMPLES: usize = 48_000;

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

/// Unicode scalar Levenshtein edit distance (works accurately for Persian & English).
pub fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    if av.is_empty() {
        return bv.len();
    }
    if bv.is_empty() {
        return av.len();
    }
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut cur = vec![0usize; bv.len() + 1];
    for (i, &ca) in av.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in bv.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bv.len()]
}

fn is_prefix_greeting(tok: &str) -> bool {
    matches!(tok, "هی" | "اهای" | "سلام" | "hey" | "hi" | "ok" | "okay")
}

/// Exact phonetic ASR variants of `"تایتان"` / `"Titan"`.
fn is_exact_wake_token(tok: &str) -> bool {
    matches!(
        tok,
        // Persian variants
        "تایتان"
            | "تیتان"
            | "تایتن"
            | "تایتون"
            | "تایدان"
            | "تایپان"
            | "تایطان"
            | "تایتال"
            | "تایتل"
            // English variants
            | "titan"
            | "titon"
            | "tyton"
            | "tytan"
            | "taitan"
            | "tighten"
            | "titaan"
            | "taytan"
            | "titen"
    )
}

/// Core stems checked with fuzzy `Levenshtein <= 1` on words with `len >= 5`.
const FUZZY_STEMS: &[&str] = &["تایتان", "تیتان", "تایتن", "تایتون", "titan", "tytan", "titon", "taitan"];

fn is_wake_token(tok: &str) -> bool {
    if is_exact_wake_token(tok) {
        return true;
    }
    if tok.chars().count() >= 5 {
        for stem in FUZZY_STEMS {
            if levenshtein(tok, stem) <= 1 {
                return true;
            }
        }
    }
    false
}

/// Matches exact & fuzzy Persian/English variants of `"تایتان"` / `"Titan"` at the start
/// of an utterance (optionally preceded by `هی`/`آهای`/`سلام`/`hey`/`hi`/`ok`),
/// stripping the wake phrase completely so it is NEVER typed into the active text box.
pub fn match_wake_word(raw: &str) -> Option<WakeMatch> {
    let orig_tokens: Vec<&str> = raw.split_whitespace().collect();
    if orig_tokens.is_empty() {
        return None;
    }

    let norm: Vec<String> = orig_tokens.iter().map(|t| normalize_token(t)).collect();
    if norm[0].is_empty() {
        return None;
    }

    let mut start_idx = 0usize;
    if is_prefix_greeting(&norm[0]) && norm.len() >= 2 {
        start_idx = 1;
    }

    let mut consumed_end: Option<usize> = None;

    // 1) Single-word exact or fuzzy match (Levenshtein <= 1 for len >= 5).
    if start_idx < norm.len() && is_wake_token(&norm[start_idx]) {
        consumed_end = Some(start_idx + 1);
    }

    // 2) Two-word split ASR variants: "تای تان", "تای تن", "تی تان", "tight an".
    if consumed_end.is_none() && start_idx + 1 < norm.len() {
        let pair = format!("{}{}", norm[start_idx], norm[start_idx + 1]);
        if matches!(pair.as_str(), "تایتان" | "تیتان" | "تایتن" | "tightan") || is_exact_wake_token(&pair)
        {
            consumed_end = Some(start_idx + 2);
        }
    }

    // 3) Merged greeting + wake phrase (e.g., "هیتایتان", "سلامتایتان", "heytitan").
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
    let rem_raw = orig_tokens[end..].join(" ");
    let remainder = rem_raw
        .trim_start_matches(|c: char| is_punct_or_diacritic(c) || c.is_whitespace())
        .trim()
        .to_string();

    Some(WakeMatch { remainder })
}

#[cfg(test)]
mod tests {
    use super::{levenshtein, match_wake_word, PcmRingBuffer, WakeMatch};

    #[test]
    fn persian_exact_and_phonetic_variants_match() {
        for phrase in [
            "تایتان",
            "تیتان!",
            "تایتن",
            "تایتون",
            "تایدان",
            "تایپان",
            "تایطان",
            "تایتال",
            "تایتل",
            "تای تان،",
            "تای تن",
            "هی تایتان",
            "آهای تایتان",
            "سلام تایتان",
            "تای‌تان",
        ] {
            assert_eq!(
                match_wake_word(phrase),
                Some(WakeMatch {
                    remainder: "".into()
                }),
                "failed to match Persian variant: {phrase}"
            );
        }
    }

    #[test]
    fn english_exact_and_phonetic_variants_match() {
        for phrase in [
            "Titan",
            "titon",
            "tyton",
            "tytan",
            "taitan",
            "tighten",
            "tight an",
            "Hey Titan!",
            "Hi Titan,",
            "OK Titan",
        ] {
            assert_eq!(
                match_wake_word(phrase),
                Some(WakeMatch {
                    remainder: "".into()
                }),
                "failed to match English variant: {phrase}"
            );
        }
    }

    #[test]
    fn fuzzy_edit_distance_matches_single_typo() {
        assert_eq!(levenshtein("تایطان", "تایتان"), 1);
        assert_eq!(levenshtein("titen", "titan"), 1);
        assert!(match_wake_word("تایمان").is_some()); // dist 1 from تایتان
        assert!(match_wake_word("titam").is_some()); // dist 1 from titan
        assert!(match_wake_word("tita").is_none()); // len 4 < 5 ignored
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
            match_wake_word("Hey Titan, open a new note"),
            Some(WakeMatch {
                remainder: "open a new note".into()
            })
        );
        assert_eq!(
            match_wake_word("tight an hello"),
            Some(WakeMatch {
                remainder: "hello".into()
            })
        );
    }

    #[test]
    fn rejects_non_wake_speech() {
        assert_eq!(match_wake_word("سلام چطوری"), None);
        assert_eq!(match_wake_word("hello world"), None);
        assert_eq!(match_wake_word("table"), None);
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

//! Evaluation helpers for ASR accuracy across English, Tamil Unicode, and Tanglish text.

/// Normalize English-oriented text for word error rate (WER) comparison.
///
/// Lowercases, strips standalone/edge punctuation while keeping apostrophes inside contractions
/// and underscores/dots inside identifiers (e.g. `idx_history_created_at`, `don't`), and
/// collapses repeated whitespace.
pub fn normalize_english(text: &str) -> String {
    let mut tokens = Vec::new();
    for raw in text.split_whitespace() {
        let lower = raw.to_lowercase();
        let trimmed = lower.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '\'');
        if !trimmed.is_empty() {
            tokens.push(trimmed.to_string());
        }
    }
    tokens.join(" ")
}

/// Compute Levenshtein edit distance between two slices of comparable items.
fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];

    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Compute Word Error Rate (WER) after whitespace/punctuation normalization.
///
/// Returns `0.0` when both normalized strings are empty, and `1.0` when the reference is empty
/// but the hypothesis contains words.
pub fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_norm = normalize_english(reference);
    let hyp_norm = normalize_english(hypothesis);
    let ref_words: Vec<&str> = ref_norm.split_whitespace().collect();
    let hyp_words: Vec<&str> = hyp_norm.split_whitespace().collect();
    if ref_words.is_empty() {
        return if hyp_words.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&ref_words, &hyp_words) as f64 / ref_words.len() as f64
}

/// Compute Unicode scalar Character Error Rate (CER), safe for Tamil and mixed-script text.
///
/// Collapses whitespace runs and compares lowercase Unicode scalar values (`char`), avoiding
/// any byte-boundary slicing issues on Indic scripts.
pub fn character_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_chars: Vec<char> = collapse_for_cer(reference);
    let hyp_chars: Vec<char> = collapse_for_cer(hypothesis);
    if ref_chars.is_empty() {
        return if hyp_chars.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&ref_chars, &hyp_chars) as f64 / ref_chars.len() as f64
}

fn collapse_for_cer(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut pending_space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// Outcome of checking high-value tokens (numbers, negations, identifiers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriticalTokenReport {
    pub expected: Vec<String>,
    pub matched: Vec<String>,
    pub missing: Vec<String>,
}

impl CriticalTokenReport {
    /// Returns `true` when every expected critical token present in the reference
    /// also appears in the hypothesis.
    pub fn exact_match(&self) -> bool {
        self.missing.is_empty()
    }
}

/// Verify that critical tokens (numbers, negations, identifiers) present in `reference`
/// are preserved accurately in `hypothesis` (case-insensitive exact token match).
pub fn check_critical_tokens(
    reference: &str,
    hypothesis: &str,
    critical_tokens: &[&str],
) -> CriticalTokenReport {
    let ref_lower = reference.to_lowercase();
    let hyp_lower = hypothesis.to_lowercase();
    let mut expected = Vec::new();
    let mut matched = Vec::new();
    let mut missing = Vec::new();

    for &token in critical_tokens {
        let key = token.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        if contains_token(&ref_lower, &key) {
            expected.push(token.to_string());
            if contains_token(&hyp_lower, &key) {
                matched.push(token.to_string());
            } else {
                missing.push(token.to_string());
            }
        }
    }

    CriticalTokenReport {
        expected,
        matched,
        missing,
    }
}

fn contains_token(haystack: &str, needle: &str) -> bool {
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '\'');
        let right_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '\'');
        if left_ok && right_ok {
            return true;
        }
        offset = start + needle.len();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_wer_normalizes_case_and_punctuation() {
        assert_eq!(
            normalize_english("Ship the SQLite patch, please! Don't drop idx_a."),
            "ship the sqlite patch please don't drop idx_a"
        );
        assert_eq!(
            word_error_rate(
                "Ship the single writer SQLite patch.",
                "ship the single writer sqlite patch"
            ),
            0.0
        );
        let wer = word_error_rate("one two three four", "one two five four");
        assert!((wer - 0.25).abs() < 1e-9);
        assert_eq!(word_error_rate("", ""), 0.0);
        assert_eq!(word_error_rate("", "hallucinated"), 1.0);
    }

    #[test]
    fn tamil_and_tanglish_cer_are_unicode_safe() {
        let tamil_ref = "வணக்கம் நண்பா";
        assert_eq!(character_error_rate(tamil_ref, tamil_ref), 0.0);
        let tanglish_ref = "வணக்கம் team please merge the SQLite patch";
        let tanglish_hyp = "வணக்கம் team please merge the SQlite patch";
        assert_eq!(character_error_rate(tanglish_ref, tanglish_hyp), 0.0);
        let diff_cer = character_error_rate("வணக்கம்", "வணக்கம");
        assert!(diff_cer > 0.0 && diff_cer < 0.25, "got cer={diff_cer}");
    }

    #[test]
    fn critical_tokens_catch_numbers_negations_and_identifiers() {
        let reference = "Do not drop idx_history_created_at; limit is 42 and version 3.14.";
        let good_hyp = "do not drop idx_history_created_at limit is 42 and version 3.14";
        let bad_hyp = "do drop history_created_at limit is 43 and version 3.14";
        let tokens = ["not", "idx_history_created_at", "42", "3.14"];

        let ok = check_critical_tokens(reference, good_hyp, &tokens);
        assert!(ok.exact_match());
        assert_eq!(ok.matched.len(), 4);

        let bad = check_critical_tokens(reference, bad_hyp, &tokens);
        assert!(!bad.exact_match());
        assert_eq!(bad.missing, vec!["not", "idx_history_created_at", "42"]);
    }
}

use std::collections::HashMap;

use similar::{ChangeTag, TextDiff};

use crate::EditSuggestion;

const MAX_SUGGESTION_TOKENS: usize = 4;
const MAX_REWRITE_RATIO: f64 = 0.60;

/// Extracts single-word or short-phrase substitutions between Agam's inserted text
/// and the user's edited text, ignoring pure whitespace noise and massive rewrites.
pub fn suggest_edits(original_text: &str, edited_text: &str) -> Vec<EditSuggestion> {
    let orig_norm = collapse_ws(original_text);
    let edit_norm = collapse_ws(edited_text);
    if orig_norm.is_empty() || edit_norm.is_empty() || orig_norm == edit_norm {
        return Vec::new();
    }

    let orig_tokens = split_words(&orig_norm);
    let edit_tokens = split_words(&edit_norm);
    if orig_tokens.is_empty() || edit_tokens.is_empty() {
        return Vec::new();
    }

    let orig_refs: Vec<&str> = orig_tokens.iter().map(String::as_str).collect();
    let edit_refs: Vec<&str> = edit_tokens.iter().map(String::as_str).collect();

    let diff = TextDiff::from_slices(&orig_refs, &edit_refs);

    let mut counts: HashMap<(String, String), u32> = HashMap::new();
    let mut changed_tokens = 0usize;

    for op in diff.ops() {
        let old_range = op.old_range();
        let new_range = op.new_range();

        let is_equal = diff.iter_changes(op).all(|c| c.tag() == ChangeTag::Equal);
        if is_equal {
            continue;
        }

        let old_len = old_range.len();
        let new_len = new_range.len();
        changed_tokens += old_len.max(new_len);

        // Only consider 1..=MAX_SUGGESTION_TOKENS replacements (not pure inserts/deletes or rewrites).
        if old_len == 0
            || new_len == 0
            || old_len > MAX_SUGGESTION_TOKENS
            || new_len > MAX_SUGGESTION_TOKENS
        {
            continue;
        }

        let old_phrase = orig_refs[old_range.clone()].join(" ");
        let new_phrase = edit_refs[new_range.clone()].join(" ");
        let old_clean = trim_outer_punct(&old_phrase);
        let new_clean = trim_outer_punct(&new_phrase);

        if old_clean.is_empty() || new_clean.is_empty() || old_clean == new_clean {
            continue;
        }

        *counts
            .entry((old_clean.to_string(), new_clean.to_string()))
            .or_insert(0) += 1;
    }

    // Ignore massive rewrites of longer texts.
    let base_len = orig_tokens.len().max(edit_tokens.len());
    if base_len >= 5 && (changed_tokens as f64) / (base_len as f64) > MAX_REWRITE_RATIO {
        return Vec::new();
    }

    let mut suggestions: Vec<EditSuggestion> = counts
        .into_iter()
        .map(|((phrase, replacement), occurrences)| EditSuggestion {
            phrase,
            replacement,
            occurrences,
        })
        .collect();

    suggestions.sort_by(|a, b| {
        b.occurrences
            .cmp(&a.occurrences)
            .then_with(|| a.phrase.cmp(&b.phrase))
            .then_with(|| a.replacement.cmp(&b.replacement))
    });

    suggestions
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_words(s: &str) -> Vec<String> {
    s.split_whitespace().map(ToString::to_string).collect()
}

fn trim_outer_punct(s: &str) -> &str {
    s.trim_matches(|c: char| !c.is_alphanumeric() && c != '+' && c != '#' && c != '.')
        .trim_end_matches('.')
        .trim_start_matches('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_extracts_single_and_phrase_substitutions() {
        let s = suggest_edits(
            "I use kubernetis and next js at work",
            "I use Kubernetes and Next.js at work",
        );
        assert_eq!(s.len(), 2);
        assert!(
            s.iter()
                .any(|e| e.phrase == "kubernetis" && e.replacement == "Kubernetes")
        );
        assert!(
            s.iter()
                .any(|e| e.phrase == "next js" && e.replacement == "Next.js")
        );
    }

    #[test]
    fn diff_aggregates_repeated_substitutions() {
        let s = suggest_edits(
            "agam is fast and agam is local",
            "Agam is fast and Agam is local",
        );
        assert_eq!(
            s,
            vec![EditSuggestion {
                phrase: "agam".into(),
                replacement: "Agam".into(),
                occurrences: 2,
            }]
        );
    }

    #[test]
    fn diff_ignores_whitespace_punctuation_and_massive_rewrites() {
        assert!(suggest_edits("hello   world", "hello world").is_empty());
        assert!(suggest_edits("hello world", "hello world.").is_empty());
        assert!(
            suggest_edits(
                "the quick brown fox jumps over the lazy dog",
                "completely different sentence about deploying rust servers today",
            )
            .is_empty()
        );
    }
}

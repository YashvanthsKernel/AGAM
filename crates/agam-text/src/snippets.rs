use aho_corasick::{AhoCorasickBuilder, MatchKind};

use crate::Snippet;
use crate::protected::{find_code_and_link_spans, has_word_boundary, map_unprotected};

/// Checks if the entire trimmed utterance (ignoring trailing sentence punctuation)
/// matches an enabled snippet trigger case-insensitively.
pub fn find_exact_snippet<'a>(text: &str, snippets: &'a [Snippet]) -> Option<&'a Snippet> {
    let trimmed = text
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';', ':'])
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    snippets
        .iter()
        .filter(|s| s.enabled && !s.trigger.trim().is_empty())
        .find(|s| s.trigger.trim().eq_ignore_ascii_case(trimmed))
}

/// Expands enabled spoken snippet triggers using case-insensitive whole-phrase matching.
///
/// Exact full-utterance matches expand directly (stripping trailing spoken punctuation).
/// Otherwise, inline whole-phrase matches are expanded longest-first outside code/link spans.
pub fn expand_snippets(text: &str, snippets: &[Snippet]) -> (String, Vec<String>) {
    let active: Vec<&Snippet> = snippets
        .iter()
        .filter(|s| s.enabled && !s.trigger.trim().is_empty())
        .collect();
    if active.is_empty() || text.is_empty() {
        return (text.to_string(), Vec::new());
    }

    if let Some(exact) = find_exact_snippet(text, snippets) {
        return (exact.expansion.clone(), vec![exact.trigger.clone()]);
    }

    let patterns: Vec<String> = active
        .iter()
        .map(|s| s.trigger.trim().to_string())
        .collect();
    let ac = match AhoCorasickBuilder::new()
        .ascii_case_insensitive(true)
        .match_kind(MatchKind::LeftmostLongest)
        .build(&patterns)
    {
        Ok(ac) => ac,
        Err(_) => return (text.to_string(), Vec::new()),
    };

    let protected = find_code_and_link_spans(text);
    let mut applied = Vec::new();

    let result = map_unprotected(text, &protected, |segment| {
        if segment.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity(segment.len());
        let mut last = 0;

        for mat in ac.find_iter(segment) {
            let start = mat.start();
            let end = mat.end();
            if !has_word_boundary(segment, start, end) {
                continue;
            }
            let snippet = active[mat.pattern().as_usize()];
            out.push_str(&segment[last..start]);
            out.push_str(&snippet.expansion);
            last = end;
            applied.push(snippet.trigger.clone());
        }
        out.push_str(&segment[last..]);
        out
    });

    (result, applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(trigger: &str, expansion: &str, enabled: bool) -> Snippet {
        Snippet {
            id: trigger.to_string(),
            trigger: trigger.to_string(),
            expansion: expansion.to_string(),
            enabled,
        }
    }

    #[test]
    fn snippet_expansion_cases() {
        let snippets = vec![
            snippet("my email", "alex@example.com", true),
            snippet("calendly link", "https://cal.example/alex", true),
            snippet("cal", "WRONG_SHORT", true),
            snippet("sig", "Best,\nAlex", true),
            snippet("off trigger", "NOPE", false),
        ];

        let (out, applied) = expand_snippets("My email.", &snippets);
        assert_eq!(out, "alex@example.com");
        assert_eq!(applied, vec!["my email"]);

        let (out, applied) = expand_snippets("Send it to my email please", &snippets);
        assert_eq!(out, "Send it to alex@example.com please");
        assert_eq!(applied, vec!["my email"]);

        let (out, applied) = expand_snippets("book via calendly link", &snippets);
        assert_eq!(out, "book via https://cal.example/alex");
        assert_eq!(applied, vec!["calendly link"]);

        let (out, applied) = expand_snippets("signal is not sig", &snippets);
        assert_eq!(out, "signal is not Best,\nAlex");
        assert_eq!(applied, vec!["sig"]);

        let (out, applied) = expand_snippets("off trigger", &snippets);
        assert_eq!(out, "off trigger");
        assert!(applied.is_empty());

        let (out, applied) = expand_snippets("run `my email` literally", &snippets);
        assert_eq!(out, "run `my email` literally");
        assert!(applied.is_empty());
    }
}

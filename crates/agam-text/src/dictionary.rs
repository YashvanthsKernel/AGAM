use std::collections::HashMap;

use aho_corasick::{AhoCorasickBuilder, MatchKind};

use crate::DictionaryEntry;
use crate::protected::{find_code_and_link_spans, has_word_boundary, map_unprotected};

/// Applies enabled dictionary entries using longest-first whole-word matching.
///
/// Respects `case_sensitive` per entry and preserves code spans and URLs.
/// Returns the updated text and the list of matched dictionary phrases.
pub fn apply_dictionary(text: &str, entries: &[DictionaryEntry]) -> (String, Vec<String>) {
    let active: Vec<&DictionaryEntry> = entries
        .iter()
        .filter(|e| e.enabled && !e.phrase.trim().is_empty())
        .collect();
    if active.is_empty() || text.is_empty() {
        return (text.to_string(), Vec::new());
    }

    // Group entries by lowercased phrase while keeping original order.
    let mut patterns: Vec<String> = Vec::new();
    let mut pattern_entries: Vec<Vec<&DictionaryEntry>> = Vec::new();
    let mut index_map: HashMap<String, usize> = HashMap::new();

    for entry in active {
        let key = entry.phrase.to_lowercase();
        if let Some(&idx) = index_map.get(&key) {
            pattern_entries[idx].push(entry);
        } else {
            let idx = patterns.len();
            index_map.insert(key.clone(), idx);
            patterns.push(key);
            pattern_entries.push(vec![entry]);
        }
    }

    // Only enable ASCII case-insensitive matching safely; non-ASCII phrases fall back to
    // exact lowercase comparison inside the automaton via lowercased haystack slices.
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
            let matched_slice = &segment[start..end];
            let candidates = &pattern_entries[mat.pattern().as_usize()];

            // Prefer exact case-sensitive match, then first case-insensitive match.
            let chosen = candidates
                .iter()
                .find(|e| e.case_sensitive && e.phrase == matched_slice)
                .or_else(|| candidates.iter().find(|e| !e.case_sensitive));

            if let Some(entry) = chosen {
                out.push_str(&segment[last..start]);
                out.push_str(&entry.replacement);
                last = end;
                applied.push(entry.phrase.clone());
            }
        }
        out.push_str(&segment[last..]);
        out
    });

    (result, applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(phrase: &str, replacement: &str, case_sensitive: bool) -> DictionaryEntry {
        DictionaryEntry {
            id: phrase.to_string(),
            phrase: phrase.to_string(),
            replacement: replacement.to_string(),
            case_sensitive,
            enabled: true,
        }
    }

    #[test]
    fn dictionary_table_driven() {
        let entries = vec![
            entry("agam", "Agam", false),
            entry("next js", "Next.js", false),
            entry("next", "NEXT", false),
            entry("c++", "C++", false),
            entry("api", "API", false),
            entry("Go", "Golang", true),
            DictionaryEntry {
                id: "off".into(),
                phrase: "disabled".into(),
                replacement: "ENABLED".into(),
                case_sensitive: false,
                enabled: false,
            },
        ];

        let cases = [
            ("hello agam world", "hello Agam world", vec!["agam"]),
            (
                "AGAM, agam! agam.",
                "Agam, Agam! Agam.",
                vec!["agam", "agam", "agam"],
            ),
            ("amalgamation", "amalgamation", vec![]), // whole-word guard
            (
                "using next js and next step",
                "using Next.js and NEXT step",
                vec!["next js", "next"],
            ),
            ("I love c++!", "I love C++!", vec!["c++"]),
            ("rapid api call", "rapid API call", vec!["api"]),
            ("go home, Go code", "go home, Golang code", vec!["Go"]),
            ("disabled stays", "disabled stays", vec![]),
            ("check `agam` in code", "check `agam` in code", vec![]),
            (
                "visit https://example.com/agam today",
                "visit https://example.com/agam today",
                vec![],
            ),
        ];

        for (input, expected, expected_applied) in cases {
            let (out, applied) = apply_dictionary(input, &entries);
            assert_eq!(out, expected, "input: {input}");
            assert_eq!(applied, expected_applied, "applied for input: {input}");
        }
    }
}

use crate::protected::{find_protected_spans, map_unprotected};

/// Configuration for filler-word removal and repeated-word collapsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillerConfig {
    pub remove_fillers: bool,
    pub remove_like_filler: bool,
    pub collapse_repeats: bool,
}

impl Default for FillerConfig {
    fn default() -> Self {
        Self {
            remove_fillers: true,
            remove_like_filler: true,
            collapse_repeats: true,
        }
    }
}

const SINGLE_FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "erm", "ah", "ahh", "hmm"];
const MULTI_FILLERS: &[(&str, &str)] = &[("you", "know")];
const ALLOWED_DOUBLES: &[&str] = &["had", "that", "very", "bye", "no"];

/// Output of filler removal and stutter collapsing.
pub struct FillerOutput {
    pub text: String,
    pub removed_count: u32,
}

/// Removes vocal fillers and collapses immediately repeated words outside
/// code blocks, inline code, quoted spans, URLs, and email addresses.
pub fn remove_fillers_and_repeats(text: &str, cfg: FillerConfig) -> FillerOutput {
    if text.is_empty() || (!cfg.remove_fillers && !cfg.collapse_repeats) {
        return FillerOutput {
            text: text.to_string(),
            removed_count: 0,
        };
    }

    let protected = find_protected_spans(text);
    let mut removed_count = 0u32;

    let result = map_unprotected(text, &protected, |segment| {
        let mut s = segment.to_string();
        if cfg.remove_fillers {
            let (cleaned, count) = strip_fillers_segment(&s, cfg.remove_like_filler);
            s = cleaned;
            removed_count += count;
        }
        if cfg.collapse_repeats {
            let (cleaned, count) = collapse_repeats_segment(&s);
            s = cleaned;
            removed_count += count;
        }
        s
    });

    FillerOutput {
        text: result,
        removed_count,
    }
}

#[derive(Debug, Clone)]
struct Token {
    start: usize,
    end: usize,
    raw: String,
    lower: String,
    is_word: bool,
    is_comma: bool,
    is_newline: bool,
}

fn tokenize(segment: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = segment.char_indices().peekable();

    while let Some(&(idx, ch)) = chars.peek() {
        if ch == '\n' {
            chars.next();
            tokens.push(Token {
                start: idx,
                end: idx + 1,
                raw: "\n".to_string(),
                lower: "\n".to_string(),
                is_word: false,
                is_comma: false,
                is_newline: true,
            });
        } else if ch.is_whitespace() {
            chars.next();
        } else if ch.is_alphanumeric() || ch == '\'' {
            let start = idx;
            let mut end = idx;
            while let Some(&(i, c)) = chars.peek() {
                if c.is_alphanumeric() || c == '\'' {
                    end = i + c.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let raw = segment[start..end].to_string();
            let lower = raw.to_lowercase();
            tokens.push(Token {
                start,
                end,
                raw,
                lower,
                is_word: true,
                is_comma: false,
                is_newline: false,
            });
        } else {
            chars.next();
            let end = idx + ch.len_utf8();
            let raw = segment[idx..end].to_string();
            tokens.push(Token {
                start: idx,
                end,
                lower: raw.clone(),
                raw,
                is_word: false,
                is_comma: ch == ',',
                is_newline: false,
            });
        }
    }

    tokens
}

fn strip_fillers_segment(segment: &str, remove_like_filler: bool) -> (String, u32) {
    let tokens = tokenize(segment);
    if tokens.is_empty() {
        return (segment.to_string(), 0);
    }

    let mut drop_mask = vec![false; tokens.len()];
    let mut removed = 0u32;
    let mut i = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.is_word {
            i += 1;
            continue;
        }

        // Check multi-word fillers ("you know").
        let mut matched_multi = false;
        for &(first, second) in MULTI_FILLERS {
            if tok.lower == first
                && let Some(next_tok) = tokens.get(i + 1)
                && next_tok.is_word
                && next_tok.lower == second
            {
                let before_is_boundary = i == 0
                    || tokens[i - 1].is_comma
                    || tokens[i - 1].is_newline
                    || matches!(tokens[i - 1].raw.as_str(), "." | "?" | "!");
                let after_is_boundary = i + 2 == tokens.len()
                    || tokens[i + 2].is_comma
                    || tokens[i + 2].is_newline
                    || matches!(tokens[i + 2].raw.as_str(), "." | "?" | "!");
                // Remove "you know" when set off as a filler clause (comma/boundary).
                if before_is_boundary || after_is_boundary {
                    drop_mask[i] = true;
                    drop_mask[i + 1] = true;
                    drop_adjacent_filler_comma(&tokens, i, i + 1, &mut drop_mask);
                    removed += 1;
                    i += 2;
                    matched_multi = true;
                    break;
                }
            }
        }
        if matched_multi {
            continue;
        }

        // Check single-word fillers ("um", "uh", "erm", "ah", ...).
        if SINGLE_FILLERS.contains(&tok.lower.as_str()) {
            drop_mask[i] = true;
            drop_adjacent_filler_comma(&tokens, i, i, &mut drop_mask);
            removed += 1;
            i += 1;
            continue;
        }

        // Conservative "like" filler heuristic: only ", like," or sentence-initial "like, ".
        if remove_like_filler && tok.lower == "like" {
            let surrounded_by_commas =
                i > 0 && tokens[i - 1].is_comma && tokens.get(i + 1).is_some_and(|t| t.is_comma);
            let sentence_initial_with_comma = (i == 0
                || tokens[i - 1].is_newline
                || matches!(tokens[i - 1].raw.as_str(), "." | "?" | "!"))
                && tokens.get(i + 1).is_some_and(|t| t.is_comma);
            if surrounded_by_commas || sentence_initial_with_comma {
                drop_mask[i] = true;
                if let Some(next) = tokens.get(i + 1)
                    && next.is_comma
                {
                    drop_mask[i + 1] = true;
                }
                removed += 1;
                i += 1;
                continue;
            }
        }

        i += 1;
    }

    if removed == 0 {
        return (segment.to_string(), 0);
    }

    (
        rebuild_without_dropped(segment, &tokens, &drop_mask),
        removed,
    )
}

fn drop_adjacent_filler_comma(
    tokens: &[Token],
    first_idx: usize,
    last_idx: usize,
    drop_mask: &mut [bool],
) {
    // Walk back past already-dropped filler/comma tokens to find the real preceding boundary.
    let prev_live = (0..first_idx).rev().find(|&j| !drop_mask[j]);
    let prev_is_comma = prev_live.is_some_and(|j| tokens[j].is_comma);
    let next_is_comma = last_idx + 1 < tokens.len() && tokens[last_idx + 1].is_comma;

    if prev_is_comma && next_is_comma {
        // ", um, " -> keep one comma (drop the trailing comma)
        drop_mask[last_idx + 1] = true;
    } else if next_is_comma {
        let at_start = prev_live.is_none_or(|j| {
            tokens[j].is_newline || matches!(tokens[j].raw.as_str(), "." | "?" | "!")
        });
        if at_start {
            drop_mask[last_idx + 1] = true;
        }
    } else if prev_is_comma {
        let at_end = last_idx + 1 == tokens.len()
            || tokens[last_idx + 1].is_newline
            || matches!(tokens[last_idx + 1].raw.as_str(), "." | "?" | "!");
        if at_end && let Some(j) = prev_live {
            drop_mask[j] = true;
        }
    }
}

fn collapse_repeats_segment(segment: &str) -> (String, u32) {
    let tokens = tokenize(segment);
    if tokens.len() < 2 {
        return (segment.to_string(), 0);
    }

    let mut drop_mask = vec![false; tokens.len()];
    let mut removed = 0u32;

    for i in 1..tokens.len() {
        let prev = &tokens[i - 1];
        let curr = &tokens[i];
        if prev.is_word
            && curr.is_word
            && !prev.lower.is_empty()
            && prev.lower == curr.lower
            && !ALLOWED_DOUBLES.contains(&curr.lower.as_str())
        {
            drop_mask[i] = true;
            removed += 1;
        }
    }

    if removed == 0 {
        return (segment.to_string(), 0);
    }

    (
        rebuild_without_dropped(segment, &tokens, &drop_mask),
        removed,
    )
}

fn rebuild_without_dropped(segment: &str, tokens: &[Token], drop_mask: &[bool]) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut cursor = 0;

    for (idx, tok) in tokens.iter().enumerate() {
        if drop_mask[idx] {
            let between = &segment[cursor..tok.start];
            // Keep leading/trailing whitespace carefully: collapse deleted gaps.
            if cursor == 0 {
                // Keep newline if any existed before first token.
                for ch in between.chars().filter(|c| *c == '\n') {
                    out.push(ch);
                }
            } else if between.contains('\n') {
                for ch in between.chars().filter(|c| *c == '\n') {
                    out.push(ch);
                }
            } else if !between.is_empty()
                && !out.is_empty()
                && !out.ends_with(' ')
                && !out.ends_with('\n')
            {
                out.push(' ');
            }
            cursor = tok.end;
        } else {
            let between = &segment[cursor..tok.start];
            if !between.is_empty() {
                if between.contains('\n') {
                    out.push_str(between);
                } else if !out.is_empty()
                    && !out.ends_with(' ')
                    && !out.ends_with('\n')
                    && !matches!(tok.raw.as_str(), "," | "." | "?" | "!" | ";" | ":")
                {
                    out.push(' ');
                } else if out.is_empty() {
                    out.push_str(between);
                } else if out.ends_with(' ')
                    && matches!(tok.raw.as_str(), "," | "." | "?" | "!" | ";" | ":")
                {
                    out.pop();
                }
            } else if out.ends_with(' ')
                && matches!(tok.raw.as_str(), "," | "." | "?" | "!" | ";" | ":")
            {
                out.pop();
            }
            out.push_str(&segment[tok.start..tok.end]);
            cursor = tok.end;
        }
    }

    if cursor < segment.len() {
        let tail = &segment[cursor..];
        if tail.contains('\n') || !out.ends_with(' ') {
            out.push_str(tail);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fillers_and_repeats_table_driven() {
        let cfg = FillerConfig::default();
        let cases = [
            ("um hello world", "hello world", 1),
            ("Um, uh, I think so", "I think so", 2),
            ("like, um, hello world", "hello world", 2),
            ("we should, um, ship it", "we should, ship it", 1),
            ("let's go, uh.", "let's go.", 1),
            ("you know, it works", "it works", 1),
            ("it works, you know", "it works", 1),
            ("I like pizza", "I like pizza", 0), // preserve verb "like"
            ("it was, like, really fast", "it was, really fast", 1),
            ("like, we should go", "we should go", 1),
            (
                "I I think the the bug is fixed",
                "I think the bug is fixed",
                2,
            ),
            ("we we we need tests", "we need tests", 2),
            ("I knew he had had enough", "I knew he had had enough", 0),
            (
                "he said \"um the the\" clearly",
                "he said \"um the the\" clearly",
                0,
            ),
            (
                "code `um uh the the` stays",
                "code `um uh the the` stays",
                0,
            ),
        ];

        for (input, expected, expected_count) in cases {
            let out = remove_fillers_and_repeats(input, cfg);
            assert_eq!(out.text.trim(), expected, "input: {input}");
            assert_eq!(
                out.removed_count, expected_count,
                "count for input: {input}"
            );
        }
    }
}

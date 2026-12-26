use crate::protected::find_code_and_link_spans;

/// Normalizes whitespace, punctuation spacing, sentence capitalization, and optional trailing punctuation.
pub fn format_casing_and_whitespace(
    text: &str,
    capitalize_sentences: bool,
    trailing_punctuation: bool,
) -> String {
    if text.is_empty() {
        return String::new();
    }

    let normalized = normalize_whitespace(text);
    if normalized.is_empty() {
        return String::new();
    }

    let cased = if capitalize_sentences {
        capitalize_text(&normalized)
    } else {
        normalized
    };

    if trailing_punctuation {
        ensure_trailing_period(&cased)
    } else {
        cased
    }
}

/// Collapses redundant horizontal spaces, caps blank lines at one, trims each line,
/// and cleans spacing around standard punctuation outside code/link spans.
pub fn normalize_whitespace(text: &str) -> String {
    let protected = find_code_and_link_spans(text);
    let spaced = if protected.is_empty() {
        normalize_whitespace_segment(text, false, false)
    } else {
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        for span in &protected {
            if span.start > cursor {
                out.push_str(&normalize_whitespace_segment(
                    &text[cursor..span.start],
                    cursor > 0,
                    true,
                ));
            }
            out.push_str(&text[span.start..span.end]);
            cursor = span.end;
        }
        if cursor < text.len() {
            out.push_str(&normalize_whitespace_segment(
                &text[cursor..],
                cursor > 0,
                false,
            ));
        }
        out
    };

    // Trim trailing spaces on each line and collapse 3+ consecutive newlines into 2.
    let mut lines = Vec::new();
    let mut empty_run = 0usize;
    for line in spaced.split('\n') {
        let trimmed = line.trim_matches(|c| c == ' ' || c == '\t');
        if trimmed.is_empty() {
            empty_run += 1;
            if empty_run <= 1 {
                lines.push(String::new());
            }
        } else {
            empty_run = 0;
            lines.push(trimmed.to_string());
        }
    }

    let joined = lines.join("\n");
    joined.trim().to_string()
}

fn normalize_whitespace_segment(
    segment: &str,
    after_protected: bool,
    before_protected: bool,
) -> String {
    let mut out = String::with_capacity(segment.len());
    let chars: Vec<char> = segment.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\r' {
            i += 1;
            continue;
        }
        if ch == '\n' {
            while out.ends_with(' ') || out.ends_with('\t') {
                out.pop();
            }
            out.push('\n');
            i += 1;
            while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
                i += 1;
            }
            continue;
        }
        if ch == ' ' || ch == '\t' {
            let allow_space = if out.is_empty() {
                after_protected
            } else {
                !out.ends_with(' ') && !out.ends_with('\n')
            };
            if allow_space {
                out.push(' ');
            }
            i += 1;
            continue;
        }
        if matches!(ch, '.' | ',' | '?' | '!' | ':' | ';' | ')' | ']') {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push(ch);
            // Ensure space after comma/colon/semicolon when followed by a letter (not 3:30 or 1,000).
            if matches!(ch, ',' | ':' | ';')
                && let Some(&next) = chars.get(i + 1)
                && next.is_alphabetic()
            {
                out.push(' ');
            }
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }

    if !before_protected {
        while out.ends_with(' ') || out.ends_with('\t') {
            out.pop();
        }
    }

    out
}

/// Capitalizes sentence starts and standalone pronoun "I" outside code/link spans.
pub fn capitalize_text(text: &str) -> String {
    let protected = find_code_and_link_spans(text);
    let mut at_sentence_start = true;

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;

    for span in &protected {
        if span.start > cursor {
            out.push_str(&capitalize_segment(
                &text[cursor..span.start],
                &mut at_sentence_start,
            ));
        }
        out.push_str(&text[span.start..span.end]);
        at_sentence_start = false;
        cursor = span.end;
    }
    if cursor < text.len() {
        out.push_str(&capitalize_segment(&text[cursor..], &mut at_sentence_start));
    }

    out
}

fn capitalize_segment(segment: &str, at_sentence_start: &mut bool) -> String {
    let chars: Vec<char> = segment.chars().collect();
    let mut out = String::with_capacity(segment.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        if *at_sentence_start && ch.is_alphabetic() {
            for upper in ch.to_uppercase() {
                out.push(upper);
            }
            *at_sentence_start = false;
            i += 1;
            continue;
        }

        // Capitalize standalone lowercase 'i' and contractions ("i'm", "i've", "i'll", "i'd").
        if ch == 'i' {
            let left_boundary = i == 0 || !chars[i - 1].is_alphanumeric();
            let right_boundary = chars.get(i + 1).is_none_or(|&n| !n.is_alphanumeric());
            if left_boundary && right_boundary {
                let is_contraction = chars.get(i + 1) == Some(&'\'')
                    && chars.get(i + 2).is_some_and(|c| c.is_alphabetic());
                let is_standalone = chars.get(i + 1) != Some(&'\'');
                if is_standalone || is_contraction {
                    out.push('I');
                    *at_sentence_start = false;
                    i += 1;
                    continue;
                }
            }
        }

        out.push(ch);

        if matches!(ch, '.' | '!' | '?') {
            // Only end a sentence if followed by whitespace, quote, or end of segment
            // (so "3.14", "Next.js", and "e.g." stay intact).
            let next = chars.get(i + 1).copied();
            if next.is_none() || next.is_some_and(|n| n.is_whitespace() || n == '"') {
                *at_sentence_start = true;
            }
        } else if ch == '\n' {
            *at_sentence_start = true;
        } else if ch.is_alphanumeric() {
            *at_sentence_start = false;
        }

        i += 1;
    }

    out
}

fn ensure_trailing_period(text: &str) -> String {
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        return String::new();
    }
    let last = trimmed.chars().next_back().unwrap_or(' ');
    if matches!(last, '.' | '!' | '?' | ':' | ';' | '`' | '"') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casing_and_whitespace_table_driven() {
        let cases = [
            ("  hello   world  ", true, false, "Hello world"),
            ("  hello   world  ", true, true, "Hello world."),
            (
                "hello world .  this is great ! i'm happy",
                true,
                false,
                "Hello world. This is great! I'm happy",
            ),
            ("one\n\n\n\ntwo", true, false, "One\n\nTwo"),
            ("check `foo  bar` now", true, false, "Check `foo  bar` now"),
            ("meeting at 3:30 pm", true, false, "Meeting at 3:30 pm"),
            ("a,b;c:d", true, false, "A, b; c: d"),
            ("already done!", true, true, "Already done!"),
            ("   \t\n  ", true, true, ""),
        ];

        for (input, cap, trail, expected) in cases {
            let out = format_casing_and_whitespace(input, cap, trail);
            assert_eq!(out, expected, "input: {input}");
            // Must be strictly idempotent.
            assert_eq!(
                format_casing_and_whitespace(&out, cap, trail),
                out,
                "not idempotent for: {out}"
            );
        }
    }
}

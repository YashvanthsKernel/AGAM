use std::ops::Range;

/// Returns byte ranges in `text` that should not be altered by prose rules
/// (fenced code blocks, inline code spans, paired quotes, URLs, and emails).
pub(crate) fn find_protected_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        // Fenced code blocks: ```...```
        if text[i..].starts_with("```") {
            if let Some(rel_end) = text[i + 3..].find("```") {
                let end = i + 3 + rel_end + 3;
                spans.push(i..end);
                i = end;
                continue;
            }
            i += 3;
            continue;
        }

        // Inline code spans: `...` (only when closed on same line/text)
        if bytes[i] == b'`' {
            if let Some(rel_end) = text[i + 1..].find('`') {
                let end = i + 1 + rel_end + 1;
                spans.push(i..end);
                i = end;
                continue;
            }
            i += 1;
            continue;
        }

        // Smart double quotes: “...”
        if text[i..].starts_with('\u{201C}') {
            let open_len = '\u{201C}'.len_utf8();
            if let Some(rel_end) = text[i + open_len..].find('\u{201D}') {
                let end = i + open_len + rel_end + '\u{201D}'.len_utf8();
                spans.push(i..end);
                i = end;
                continue;
            }
            i += open_len;
            continue;
        }

        // ASCII double quotes: "..." (only paired)
        if bytes[i] == b'"' {
            if let Some(rel_end) = text[i + 1..].find('"') {
                let end = i + 1 + rel_end + 1;
                spans.push(i..end);
                i = end;
                continue;
            }
            i += 1;
            continue;
        }

        // URLs: http://, https://, www.
        if (text[i..].starts_with("https://")
            || text[i..].starts_with("http://")
            || text[i..].starts_with("www."))
            && is_url_start(text, i)
        {
            let mut end = i;
            for (rel, ch) in text[i..].char_indices() {
                if ch.is_whitespace() {
                    break;
                }
                end = i + rel + ch.len_utf8();
            }
            // Strip trailing sentence punctuation from URL boundary.
            while end > i {
                let prev = text[i..end].chars().next_back().unwrap_or(' ');
                if matches!(prev, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']') {
                    end -= prev.len_utf8();
                } else {
                    break;
                }
            }
            if end > i {
                spans.push(i..end);
                i = end;
                continue;
            }
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    // Email spans (when not already covered by an existing protected span).
    let mut email_spans = Vec::new();
    for (start, token_end) in iter_whitespace_tokens(text) {
        let token = &text[start..token_end];
        let trimmed = token.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
        let lead_trim = token.trim_start_matches(['(', '[']);
        let lead_offset = token.len() - lead_trim.len();
        let core = trimmed.get(lead_offset..).unwrap_or("");
        if looks_like_email(core) {
            let s = start + lead_offset;
            let e = s + core.len();
            if !spans.iter().any(|r| r.start <= s && r.end >= e) {
                email_spans.push(s..e);
            }
        }
    }
    spans.extend(email_spans);
    spans.sort_by_key(|r| (r.start, r.end));
    merge_spans(spans)
}

/// Returns byte ranges in `text` for code spans only (` ```...``` `, `` `...` ``) and URLs/emails.
pub(crate) fn find_code_and_link_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if text[i..].starts_with("```") {
            if let Some(rel_end) = text[i + 3..].find("```") {
                let end = i + 3 + rel_end + 3;
                spans.push(i..end);
                i = end;
                continue;
            }
            i += 3;
            continue;
        }
        if bytes[i] == b'`' {
            if let Some(rel_end) = text[i + 1..].find('`') {
                let end = i + 1 + rel_end + 1;
                spans.push(i..end);
                i = end;
                continue;
            }
            i += 1;
            continue;
        }
        if (text[i..].starts_with("https://")
            || text[i..].starts_with("http://")
            || text[i..].starts_with("www."))
            && is_url_start(text, i)
        {
            let mut end = i;
            for (rel, ch) in text[i..].char_indices() {
                if ch.is_whitespace() {
                    break;
                }
                end = i + rel + ch.len_utf8();
            }
            while end > i {
                let prev = text[i..end].chars().next_back().unwrap_or(' ');
                if matches!(prev, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']') {
                    end -= prev.len_utf8();
                } else {
                    break;
                }
            }
            if end > i {
                spans.push(i..end);
                i = end;
                continue;
            }
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    spans.sort_by_key(|r| (r.start, r.end));
    merge_spans(spans)
}

fn is_url_start(text: &str, idx: usize) -> bool {
    match text[..idx].chars().next_back() {
        None => true,
        Some(ch) => ch.is_whitespace() || matches!(ch, '(' | '[' | '<' | '"' | '\''),
    }
}

fn iter_whitespace_tokens(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(s) = start.take() {
                out.push((s, idx));
            }
        } else if start.is_none() {
            start = Some(idx);
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

fn looks_like_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn merge_spans(spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = merged.last_mut()
            && span.start <= last.end
        {
            if span.end > last.end {
                last.end = span.end;
            }
            continue;
        }
        merged.push(span);
    }
    merged
}

/// Applies `transform` only to segments outside `protected` byte ranges.
pub(crate) fn map_unprotected<F>(text: &str, protected: &[Range<usize>], mut transform: F) -> String
where
    F: FnMut(&str) -> String,
{
    if protected.is_empty() {
        return transform(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for span in protected {
        if span.start > cursor {
            out.push_str(&transform(&text[cursor..span.start]));
        }
        out.push_str(&text[span.start..span.end]);
        cursor = span.end;
    }
    if cursor < text.len() {
        out.push_str(&transform(&text[cursor..]));
    }
    out
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Checks word boundaries at the edges of `pattern` within `haystack[start..end]`.
/// Only enforces a boundary on an edge if that edge character is itself a word char,
/// so punctuation-edged terms like `C++` or `.NET` still match properly.
pub(crate) fn has_word_boundary(haystack: &str, start: usize, end: usize) -> bool {
    let matched = &haystack[start..end];
    let starts_word = matched.chars().next().is_some_and(is_word_char);
    let ends_word = matched.chars().next_back().is_some_and(is_word_char);

    let left_ok = if starts_word {
        haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c))
    } else {
        true
    };

    let right_ok = if ends_word {
        haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_word_char(c))
    } else {
        true
    };

    left_ok && right_ok
}

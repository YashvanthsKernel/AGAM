/// Escape an arbitrary user search string into a safe SQLite FTS5 `MATCH` expression.
///
/// Each whitespace-separated token is double-quoted with internal quotes doubled so FTS5
/// operators (`OR`, `AND`, `NOT`, `NEAR`), column qualifiers (`col:val`), unbalanced quotes,
/// and punctuation (`C++`, `foo-bar`) never cause syntax errors. A trailing `*` on a token
/// with at least one non-`*` character is preserved outside the quotes for prefix search.
///
/// Returns `None` if the input contains no searchable tokens.
pub fn escape_fts5_query(input: &str) -> Option<String> {
    let mut parts = Vec::new();
    for raw in input.split_whitespace() {
        let has_prefix_wildcard = raw.ends_with('*') && raw.len() > 1;
        let core = if has_prefix_wildcard {
            &raw[..raw.len() - 1]
        } else {
            raw
        };
        if core.is_empty() {
            continue;
        }
        // Reject tokens made exclusively of punctuation that cannot match anything useful
        // after FTS5 tokenization? Keep them quoted — FTS5 parses quoted punctuation safely.
        // Exception: a quoted string with zero alphanumerics can match nothing and in some
        // FTS5 configs evaluates as an empty expression; skip pure-symbol tokens unless all
        // tokens would be skipped, in which case return None.
        let has_alnum = core.chars().any(|c| c.is_alphanumeric());
        if !has_alnum {
            continue;
        }
        let escaped = core.replace('"', "\"\"");
        if has_prefix_wildcard {
            parts.push(format!("\"{escaped}\"*"));
        } else {
            parts.push(format!("\"{escaped}\""));
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_whitespace_return_none() {
        assert_eq!(escape_fts5_query(""), None);
        assert_eq!(escape_fts5_query("   \t\n  "), None);
        assert_eq!(escape_fts5_query("+++ *** ()"), None);
    }

    #[test]
    fn quotes_plain_tokens_and_preserves_prefix() {
        assert_eq!(
            escape_fts5_query("hello world"),
            Some("\"hello\" \"world\"".to_string())
        );
        assert_eq!(escape_fts5_query("tran*"), Some("\"tran\"*".to_string()));
    }

    #[test]
    fn escapes_operators_quotes_and_punctuation() {
        assert_eq!(
            escape_fts5_query("foo OR bar NOT baz"),
            Some("\"foo\" \"OR\" \"bar\" \"NOT\" \"baz\"".to_string())
        );
        assert_eq!(
            escape_fts5_query("\"unclosed quote"),
            Some("\"\"\"unclosed\" \"quote\"".to_string())
        );
        assert_eq!(
            escape_fts5_query("foo-bar col:val C++"),
            Some("\"foo-bar\" \"col:val\" \"C++\"".to_string())
        );
        assert_eq!(escape_fts5_query("*"), None);
    }
}

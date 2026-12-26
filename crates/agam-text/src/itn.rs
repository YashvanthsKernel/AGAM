use crate::protected::{find_protected_spans, map_unprotected};

/// Configuration for rule-based inverse text normalization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItnConfig {
    pub numbers: bool,
    pub currency: bool,
    pub percentages: bool,
    pub ordinals: bool,
    pub email_cues: bool,
}

impl Default for ItnConfig {
    fn default() -> Self {
        Self {
            numbers: true,
            currency: true,
            percentages: true,
            ordinals: true,
            email_cues: true,
        }
    }
}

const KNOWN_TLDS: &[&str] = &[
    "com", "org", "net", "io", "dev", "ai", "edu", "gov", "co", "uk", "de", "fr", "in", "app",
    "me", "us",
];

/// Applies rule-based inverse text normalization outside protected code/quote/URL/email spans.
pub fn normalize_itn(text: &str, cfg: ItnConfig) -> String {
    if text.is_empty()
        || (!cfg.numbers && !cfg.currency && !cfg.percentages && !cfg.ordinals && !cfg.email_cues)
    {
        return text.to_string();
    }

    let protected = find_protected_spans(text);
    map_unprotected(text, &protected, |segment| {
        let mut s = segment.to_string();
        if cfg.email_cues {
            s = normalize_email_cues(&s);
        }
        if cfg.numbers || cfg.currency || cfg.percentages || cfg.ordinals {
            s = normalize_numbers_segment(&s, cfg);
        }
        s
    })
}

fn word_value_small(w: &str) -> Option<u64> {
    match w {
        "zero" | "oh" => Some(0),
        "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        "eleven" => Some(11),
        "twelve" => Some(12),
        "thirteen" => Some(13),
        "fourteen" => Some(14),
        "fifteen" => Some(15),
        "sixteen" => Some(16),
        "seventeen" => Some(17),
        "eighteen" => Some(18),
        "nineteen" => Some(19),
        _ => None,
    }
}

fn word_value_tens(w: &str) -> Option<u64> {
    match w {
        "twenty" => Some(20),
        "thirty" => Some(30),
        "forty" => Some(40),
        "fifty" => Some(50),
        "sixty" => Some(60),
        "seventy" => Some(70),
        "eighty" => Some(80),
        "ninety" => Some(90),
        _ => None,
    }
}

fn word_value_scale(w: &str) -> Option<u64> {
    match w {
        "hundred" => Some(100),
        "thousand" => Some(1_000),
        "million" => Some(1_000_000),
        _ => None,
    }
}

fn ordinal_word_value(w: &str) -> Option<u64> {
    match w {
        "first" => Some(1),
        "second" => Some(2),
        "third" => Some(3),
        "fourth" => Some(4),
        "fifth" => Some(5),
        "sixth" => Some(6),
        "seventh" => Some(7),
        "eighth" => Some(8),
        "ninth" => Some(9),
        "tenth" => Some(10),
        "eleventh" => Some(11),
        "twelfth" => Some(12),
        "thirteenth" => Some(13),
        "fourteenth" => Some(14),
        "fifteenth" => Some(15),
        "sixteenth" => Some(16),
        "seventeenth" => Some(17),
        "eighteenth" => Some(18),
        "nineteenth" => Some(19),
        "twentieth" => Some(20),
        "thirtieth" => Some(30),
        "fortieth" => Some(40),
        "fiftieth" => Some(50),
        "sixtieth" => Some(60),
        "seventieth" => Some(70),
        "eightieth" => Some(80),
        "ninetieth" => Some(90),
        "hundredth" => Some(100),
        "thousandth" => Some(1_000),
        _ => None,
    }
}

fn format_ordinal(n: u64) -> String {
    let suffix = match n % 100 {
        11..=13 => "th",
        _ => match n % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    format!("{n}{suffix}")
}

#[derive(Clone)]
struct SpanToken {
    start: usize,
    end: usize,
    lower: String,
    is_word: bool,
    is_hyphen: bool,
}

fn tokenize_itn(segment: &str) -> Vec<SpanToken> {
    let mut out = Vec::new();
    let mut chars = segment.char_indices().peekable();

    while let Some(&(idx, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
        } else if ch.is_alphanumeric() {
            let start = idx;
            let mut end = idx;
            while let Some(&(i, c)) = chars.peek() {
                if c.is_alphanumeric() {
                    end = i + c.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(SpanToken {
                start,
                end,
                lower: segment[start..end].to_lowercase(),
                is_word: true,
                is_hyphen: false,
            });
        } else {
            chars.next();
            let end = idx + ch.len_utf8();
            out.push(SpanToken {
                start: idx,
                end,
                lower: segment[idx..end].to_string(),
                is_word: false,
                is_hyphen: ch == '-',
            });
        }
    }
    out
}

/// Attempts to parse a cardinal number starting at `tokens[start]`.
/// Returns `(value, end_exclusive_token_index, single_word_oh_or_one)`.
fn parse_cardinal(tokens: &[SpanToken], start: usize) -> Option<(u64, usize, bool)> {
    let mut idx = start;
    let first = tokens.get(idx)?;
    if !first.is_word {
        return None;
    }

    // Never treat standalone "oh" as zero in normal prose.
    if first.lower == "oh" {
        return None;
    }

    // Allow "a hundred" / "a thousand" / "a million" (but never standalone "a").
    if first.lower == "a" {
        let next = tokens.get(idx + 1)?;
        if let Some(scale) = word_value_scale(&next.lower) {
            return Some((scale, idx + 2, false));
        }
        return None;
    }

    let mut total: u64 = 0;
    let mut current: u64 = 0;
    let mut consumed = 0usize;

    while let Some(tok) = tokens.get(idx) {
        if tok.is_hyphen && consumed > 0 {
            if let Some(next) = tokens.get(idx + 1)
                && (word_value_small(&next.lower).is_some()
                    || word_value_tens(&next.lower).is_some()
                    || word_value_scale(&next.lower).is_some())
            {
                idx += 1;
                continue;
            }
            break;
        }
        if !tok.is_word {
            break;
        }

        // Allow "and" between scale and smaller value (e.g. "one hundred and twenty").
        if tok.lower == "and" && current >= 100 {
            if let Some(next) = tokens.get(idx + 1)
                && next.is_word
                && (word_value_small(&next.lower).is_some()
                    || word_value_tens(&next.lower).is_some())
            {
                idx += 1;
                continue;
            }
            break;
        }

        if let Some(val) = word_value_small(&tok.lower) {
            if tok.lower == "oh" {
                break;
            }
            if val == 0 && consumed > 0 {
                break;
            }
            current += val;
            consumed += 1;
            idx += 1;
            // A small number after a tens/small is rare unless followed by a scale ("two hundred").
            if consumed >= 2
                && tokens
                    .get(idx)
                    .is_none_or(|t| !t.is_word || word_value_scale(&t.lower).is_none())
            {
                break;
            }
        } else if let Some(val) = word_value_tens(&tok.lower) {
            current += val;
            consumed += 1;
            idx += 1;
        } else if let Some(scale) = word_value_scale(&tok.lower) {
            if consumed == 0 {
                current = 1;
            }
            if scale == 100 {
                current = current.saturating_mul(100);
            } else {
                total = total.saturating_add(current.saturating_mul(scale));
                current = 0;
            }
            consumed += 1;
            idx += 1;
        } else {
            break;
        }
    }

    if consumed == 0 {
        return None;
    }

    let is_standalone_one = consumed == 1 && first.lower == "one";
    Some((total.saturating_add(current), idx, is_standalone_one))
}

fn is_numeric_string(s: &str) -> Option<u64> {
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn normalize_numbers_segment(segment: &str, cfg: ItnConfig) -> String {
    let tokens = tokenize_itn(segment);
    if tokens.is_empty() {
        return segment.to_string();
    }

    let mut out = String::with_capacity(segment.len());
    let mut cursor = 0usize;
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.is_word {
            i += 1;
            continue;
        }

        // Handle compound ordinals like "twenty first" / "twenty-first".
        if cfg.ordinals {
            if let Some(tens) = word_value_tens(&tok.lower) {
                let next_idx = if tokens.get(i + 1).is_some_and(|t| t.is_hyphen) {
                    i + 2
                } else {
                    i + 1
                };
                if let Some(ord_tok) = tokens.get(next_idx)
                    && ord_tok.is_word
                    && let Some(unit) = ordinal_word_value(&ord_tok.lower)
                    && (1..=9).contains(&unit)
                {
                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&format_ordinal(tens + unit));
                    cursor = ord_tok.end;
                    i = next_idx + 1;
                    continue;
                }
            }

            if let Some(ord_val) = ordinal_word_value(&tok.lower) {
                // Avoid turning duration "one second" / "a second" into "1 2nd".
                let is_duration_second = tok.lower == "second"
                    && i > 0
                    && tokens[i - 1].is_word
                    && (matches!(tokens[i - 1].lower.as_str(), "a" | "per" | "every" | "one")
                        || is_numeric_string(&tokens[i - 1].lower).is_some());
                if !is_duration_second {
                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&format_ordinal(ord_val));
                    cursor = tok.end;
                    i += 1;
                    continue;
                }
            }
        }

        // Parse numeric value either from existing digits or spelled-out words.
        let parsed = if let Some(digits) = is_numeric_string(&tok.lower) {
            Some((digits, i + 1, false, false))
        } else {
            parse_cardinal(&tokens, i).map(|(v, next, is_one)| (v, next, is_one, true))
        };

        if let Some((val, next_i, is_standalone_one, was_words)) = parsed {
            let next_tok = tokens.get(next_i);

            // Percentages: "<n> percent" / "<n> per cent"
            if cfg.percentages
                && let Some(nt) = next_tok
                && nt.is_word
            {
                if nt.lower == "percent" {
                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&format!("{val}%"));
                    cursor = nt.end;
                    i = next_i + 1;
                    continue;
                }
                if nt.lower == "per"
                    && let Some(nt2) = tokens.get(next_i + 1)
                    && nt2.is_word
                    && nt2.lower == "cent"
                {
                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&format!("{val}%"));
                    cursor = nt2.end;
                    i = next_i + 2;
                    continue;
                }
            }

            // Currency: "<n> dollar(s) [and <c> cent(s)]", "<n> cent(s)", "<n> euro(s)", "<n> pound(s)"
            if cfg.currency
                && let Some(nt) = next_tok
                && nt.is_word
            {
                let symbol = match nt.lower.as_str() {
                    "dollar" | "dollars" => Some("$"),
                    "euro" | "euros" => Some("€"),
                    "pound" | "pounds" => Some("£"),
                    _ => None,
                };
                if let Some(sym) = symbol {
                    let mut final_end = nt.end;
                    let mut consumed_to = next_i + 1;
                    let mut formatted = format!("{sym}{val}");

                    if sym == "$" {
                        let maybe_and = tokens.get(next_i + 1);
                        let cents_start =
                            if maybe_and.is_some_and(|t| t.is_word && t.lower == "and") {
                                next_i + 2
                            } else {
                                next_i + 1
                            };
                        let cents_parsed = tokens.get(cents_start).and_then(|ct| {
                            is_numeric_string(&ct.lower)
                                .map(|c| (c, cents_start + 1))
                                .or_else(|| {
                                    parse_cardinal(&tokens, cents_start).map(|(c, ne, _)| (c, ne))
                                })
                        });
                        if let Some((cents, cents_end)) = cents_parsed
                            && cents < 100
                            && let Some(cent_word) = tokens.get(cents_end)
                            && cent_word.is_word
                            && matches!(cent_word.lower.as_str(), "cent" | "cents")
                        {
                            formatted = format!("${val}.{cents:02}");
                            final_end = cent_word.end;
                            consumed_to = cents_end + 1;
                        }
                    }

                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&formatted);
                    cursor = final_end;
                    i = consumed_to;
                    continue;
                }

                if matches!(nt.lower.as_str(), "cent" | "cents") {
                    out.push_str(&segment[cursor..tok.start]);
                    out.push_str(&format!("{val}¢"));
                    cursor = nt.end;
                    i = next_i + 1;
                    continue;
                }
            }

            // Plain cardinal number conversion (skip standalone pronoun "one").
            if cfg.numbers && was_words && !is_standalone_one {
                out.push_str(&segment[cursor..tok.start]);
                out.push_str(&val.to_string());
                cursor = tokens[next_i - 1].end;
                i = next_i;
                continue;
            }

            if was_words && is_standalone_one {
                i = next_i;
                continue;
            }
        }

        i += 1;
    }

    out.push_str(&segment[cursor..]);
    out
}

/// Converts spoken email patterns like `alice dot smith at example dot com` -> `alice.smith@example.com`.
fn normalize_email_cues(segment: &str) -> String {
    let tokens = tokenize_itn(segment);
    if tokens.len() < 5 {
        return segment.to_string();
    }

    let mut out = String::with_capacity(segment.len());
    let mut cursor = 0usize;
    let mut i = 0usize;

    while i < tokens.len() {
        if tokens[i].is_word && tokens[i].lower == "at" && i >= 1 {
            // Walk left to capture local part: word (dot word)*
            let mut local_parts = Vec::new();
            let mut l = i;
            if tokens[l - 1].is_word && tokens[l - 1].lower != "dot" {
                l -= 1;
                local_parts.push(tokens[l].lower.as_str());
                while l >= 2
                    && tokens[l - 1].is_word
                    && tokens[l - 1].lower == "dot"
                    && tokens[l - 2].is_word
                    && tokens[l - 2].lower != "dot"
                {
                    l -= 2;
                    local_parts.push(tokens[l].lower.as_str());
                }
                local_parts.reverse();
            }

            // Walk right to capture domain: word (dot word)+ ending in known TLD
            let mut domain_parts = Vec::new();
            let mut r = i + 1;
            if r < tokens.len() && tokens[r].is_word && tokens[r].lower != "dot" {
                domain_parts.push(tokens[r].lower.as_str());
                r += 1;
                while r + 1 < tokens.len()
                    && tokens[r].is_word
                    && tokens[r].lower == "dot"
                    && tokens[r + 1].is_word
                    && tokens[r + 1].lower != "dot"
                {
                    domain_parts.push(tokens[r + 1].lower.as_str());
                    r += 2;
                }
            }

            if !local_parts.is_empty()
                && domain_parts.len() >= 2
                && domain_parts
                    .last()
                    .is_some_and(|tld| KNOWN_TLDS.contains(tld))
            {
                let start_byte = tokens[l].start;
                let end_byte = tokens[r - 1].end;
                if start_byte >= cursor {
                    out.push_str(&segment[cursor..start_byte]);
                    out.push_str(&local_parts.join("."));
                    out.push('@');
                    out.push_str(&domain_parts.join("."));
                    cursor = end_byte;
                    i = r;
                    continue;
                }
            }
        }
        i += 1;
    }

    out.push_str(&segment[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn itn_table_driven() {
        let cfg = ItnConfig::default();
        let cases = [
            ("zero", "0"),
            ("forty two", "42"),
            ("one hundred", "100"),
            ("one hundred twenty five", "125"),
            ("one hundred and five", "105"),
            ("two thousand", "2000"),
            ("three thousand five hundred", "3500"),
            ("a hundred people", "100 people"),
            ("twenty five percent", "25%"),
            ("five dollars", "$5"),
            ("one dollar", "$1"),
            ("twelve dollars and fifty cents", "$12.50"),
            ("fifty cents", "50¢"),
            ("ten euros", "€10"),
            ("twenty pounds", "£20"),
            ("this is the first test", "this is the 1st test"),
            ("twenty first century", "21st century"),
            ("wait one second please", "wait one second please"),
            ("one of the best", "one of the best"),
            ("email alice at example dot com", "email alice@example.com"),
            (
                "reach bob dot smith at acme dot io today",
                "reach bob.smith@acme.io today",
            ),
            ("meet me at the park", "meet me at the park"),
            (
                "code `twenty five percent` stays",
                "code `twenty five percent` stays",
            ),
        ];

        for (input, expected) in cases {
            let out = normalize_itn(input, cfg);
            assert_eq!(out, expected, "input: {input}");
        }
    }
}

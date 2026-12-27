use aho_corasick::{AhoCorasickBuilder, MatchKind};

use crate::VoiceCommand;
use crate::protected::{find_code_and_link_spans, has_word_boundary, map_unprotected};

/// Built-in voice commands supported out of the box.
pub fn default_voice_commands() -> Vec<VoiceCommand> {
    let pairs = [
        ("builtin_new_paragraph", "new paragraph", "new_paragraph"),
        ("builtin_new_line", "new line", "new_line"),
        ("builtin_newline", "newline", "new_line"),
        ("builtin_bullet_point", "bullet point", "bullet_point"),
        ("builtin_new_bullet", "new bullet", "bullet_point"),
        (
            "builtin_exclamation_point",
            "exclamation point",
            "exclamation_mark",
        ),
        (
            "builtin_exclamation_mark",
            "exclamation mark",
            "exclamation_mark",
        ),
        ("builtin_question_mark", "question mark", "question_mark"),
        ("builtin_full_stop", "full stop", "period"),
        ("builtin_period", "period", "period"),
        ("builtin_comma", "comma", "comma"),
        ("builtin_semicolon", "semicolon", "semicolon"),
        ("builtin_colon", "colon", "colon"),
        ("builtin_open_quote", "open quote", "open_quote"),
        ("builtin_close_quote", "close quote", "close_quote"),
        ("builtin_scratch_that", "scratch that", "scratch_that"),
    ];
    pairs
        .into_iter()
        .map(|(id, phrase, action)| VoiceCommand {
            id: id.to_string(),
            phrase: phrase.to_string(),
            action: action.to_string(),
            enabled: true,
        })
        .collect()
}

/// Output of applying spoken commands to a transcript.
pub struct CommandOutput {
    pub text: String,
    pub matched_command: Option<VoiceCommand>,
}

/// Applies built-in and custom enabled voice commands.
///
/// If the entire utterance matches a single command (case-insensitive), `matched_command`
/// is returned. Inline formatting commands (`new line`, `period`, `comma`, `scratch that`,
/// etc.) are always applied across unprotected spans with clean spacing around punctuation.
pub fn apply_commands(text: &str, custom_commands: &[VoiceCommand]) -> CommandOutput {
    if text.is_empty() {
        return CommandOutput {
            text: String::new(),
            matched_command: None,
        };
    }

    // Build effective command list: custom commands take precedence over defaults.
    let mut effective: Vec<VoiceCommand> = custom_commands
        .iter()
        .filter(|c| c.enabled && !c.phrase.trim().is_empty())
        .cloned()
        .collect();
    for def in default_voice_commands() {
        if !effective
            .iter()
            .any(|c| c.phrase.trim().eq_ignore_ascii_case(&def.phrase))
        {
            effective.push(def);
        }
    }

    // Check if the entire utterance is a single command match.
    let normalized_whole = text
        .trim()
        .trim_end_matches(['.', '!', '?', ',', ';', ':'])
        .trim();
    let matched_whole = effective
        .iter()
        .find(|c| c.phrase.trim().eq_ignore_ascii_case(normalized_whole))
        .cloned();

    // If it's a custom non-formatting command matching the entire utterance, return it cleanly.
    if let Some(ref cmd) = matched_whole
        && !is_inline_action(&cmd.action)
    {
        return CommandOutput {
            text: String::new(),
            matched_command: Some(cmd.clone()),
        };
    }

    let patterns: Vec<String> = effective
        .iter()
        .map(|c| c.phrase.trim().to_string())
        .collect();
    let ac = match AhoCorasickBuilder::new()
        .ascii_case_insensitive(true)
        .match_kind(MatchKind::LeftmostLongest)
        .build(&patterns)
    {
        Ok(ac) => ac,
        Err(_) => {
            return CommandOutput {
                text: text.to_string(),
                matched_command: matched_whole,
            };
        }
    };

    let protected = find_code_and_link_spans(text);
    let mut matched_command = matched_whole;

    let result = map_unprotected(text, &protected, |segment| {
        apply_inline_commands_segment(segment, &ac, &effective, &mut matched_command)
    });

    CommandOutput {
        text: result,
        matched_command,
    }
}

fn is_inline_action(action: &str) -> bool {
    matches!(
        action,
        "new_line"
            | "new_paragraph"
            | "period"
            | "comma"
            | "question_mark"
            | "exclamation_mark"
            | "colon"
            | "semicolon"
            | "open_quote"
            | "close_quote"
            | "bullet_point"
            | "scratch_that"
    )
}

fn apply_inline_commands_segment(
    segment: &str,
    ac: &aho_corasick::AhoCorasick,
    commands: &[VoiceCommand],
    matched_command: &mut Option<VoiceCommand>,
) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut last = 0;

    for mat in ac.find_iter(segment) {
        let start = mat.start();
        let end = mat.end();
        if !has_word_boundary(segment, start, end) {
            continue;
        }
        let cmd = &commands[mat.pattern().as_usize()];
        if !is_inline_action(&cmd.action) {
            continue;
        }

        // Guard against firing inline punctuation commands inside normal prose
        // only when it's a clearly non-command phrase? Wait: the brief explicitly asks for
        // "period" -> ".", "comma" -> ",", etc. Apply them cleanly with spacing normalization.
        let before = &segment[last..start];
        out.push_str(before);
        last = end;

        match cmd.action.as_str() {
            "new_line" => {
                trim_trailing_hspaces(&mut out);
                out.push('\n');
                last = skip_leading_hspaces(segment, last);
            }
            "new_paragraph" => {
                trim_trailing_hspaces(&mut out);
                out.push_str("\n\n");
                last = skip_leading_hspaces(segment, last);
            }
            "bullet_point" => {
                trim_trailing_hspaces(&mut out);
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("- ");
                last = skip_leading_hspaces(segment, last);
            }
            "period" => {
                push_punctuation(&mut out, '.');
                last = skip_redundant_trailing_punct(segment, last, '.');
            }
            "comma" => {
                push_punctuation(&mut out, ',');
                last = skip_redundant_trailing_punct(segment, last, ',');
            }
            "question_mark" => {
                push_punctuation(&mut out, '?');
                last = skip_redundant_trailing_punct(segment, last, '?');
            }
            "exclamation_mark" => {
                push_punctuation(&mut out, '!');
                last = skip_redundant_trailing_punct(segment, last, '!');
            }
            "colon" => {
                push_punctuation(&mut out, ':');
                last = skip_redundant_trailing_punct(segment, last, ':');
            }
            "semicolon" => {
                push_punctuation(&mut out, ';');
                last = skip_redundant_trailing_punct(segment, last, ';');
            }
            "open_quote" => {
                out.push('"');
                last = skip_leading_hspaces(segment, last);
            }
            "close_quote" => {
                trim_trailing_hspaces(&mut out);
                out.push('"');
            }
            "scratch_that" => {
                scratch_last_clause(&mut out);
                last = skip_leading_hspaces(segment, last);
                if matched_command.is_none() {
                    *matched_command = Some(cmd.clone());
                }
            }
            _ => {}
        }
    }

    out.push_str(&segment[last..]);
    out
}

fn trim_trailing_hspaces(s: &mut String) {
    while s.ends_with(' ') || s.ends_with('\t') {
        s.pop();
    }
}

fn skip_leading_hspaces(s: &str, mut idx: usize) -> usize {
    while idx < s.len() {
        match s.as_bytes()[idx] {
            b' ' | b'\t' => idx += 1,
            _ => break,
        }
    }
    idx
}

fn push_punctuation(out: &mut String, punct: char) {
    trim_trailing_hspaces(out);
    if matches!(
        out.chars().next_back(),
        Some('.' | ',' | '?' | '!' | ':' | ';')
    ) {
        // Avoid doubled punctuation when ASR already emitted one before the voice command.
        if out.ends_with(punct) {
            return;
        }
        out.pop();
    }
    out.push(punct);
}

/// Skip a single redundant punctuation mark emitted by ASR immediately after a spoken
/// punctuation command (e.g. `"patch period."` -> `"patch."`, `"wait period..."` -> `"wait..."`),
/// while leaving attached tokens like `".5"` intact.
fn skip_redundant_trailing_punct(segment: &str, mut idx: usize, punct: char) -> usize {
    let rest = &segment[idx..];
    if let Some(ch) = rest.chars().next()
        && matches!(ch, '.' | ',' | '?' | '!' | ':' | ';')
    {
        let after = &rest[ch.len_utf8()..];
        let is_attached_token = after.chars().next().is_some_and(|c| c.is_alphanumeric());
        if (ch == punct || matches!(ch, '.' | ',')) && !is_attached_token {
            idx += ch.len_utf8();
        }
    }
    idx
}

fn scratch_last_clause(out: &mut String) {
    // Trim trailing spaces and soft punctuation right before "scratch that".
    while let Some(ch) = out.chars().next_back() {
        if ch.is_whitespace() && ch != '\n' || matches!(ch, ',' | ';' | ':') {
            out.pop();
        } else {
            break;
        }
    }
    // Truncate back to the most recent sentence/clause boundary.
    let mut cut_at: Option<usize> = None;
    for (idx, ch) in out.char_indices().rev() {
        if matches!(ch, '.' | '?' | '!' | '\n' | ';' | ':') {
            cut_at = Some(idx + ch.len_utf8());
            break;
        }
        if ch == ',' {
            // Drop the comma too so we don't leave a dangling comma.
            cut_at = Some(idx);
            break;
        }
    }
    match cut_at {
        Some(pos) => out.truncate(pos),
        None => out.clear(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_commands_table_driven() {
        let cases = [
            ("hello world period", "hello world."),
            ("hello world. period", "hello world."),
            (
                "ship the single-writer SQ Lite patch period.",
                "ship the single-writer SQ Lite patch.",
            ),
            ("wait period...", "wait..."),
            ("one comma two comma three", "one, two, three"),
            ("really question mark", "really?"),
            ("really question mark?", "really?"),
            ("awesome exclamation point", "awesome!"),
            ("wow exclamation mark", "wow!"),
            ("note colon remember this", "note: remember this"),
            ("first semicolon second", "first; second"),
            ("line one new line line two", "line one\nline two"),
            ("para one new paragraph para two", "para one\n\npara two"),
            (
                "items bullet point milk bullet point eggs",
                "items\n- milk\n- eggs",
            ),
            (
                "he said open quote hello close quote today",
                "he said \"hello\" today",
            ),
            ("first sentence. oops wrong scratch that", "first sentence."),
            ("meet at five, actually six scratch that", "meet at five"),
            ("just delete everything scratch that", ""),
            ("literal `new line` stays", "literal `new line` stays"),
        ];

        for (input, expected) in cases {
            let out = apply_commands(input, &[]);
            assert_eq!(out.text, expected, "input: {input}");
        }
    }

    #[test]
    fn custom_non_inline_command_matches_whole_utterance() {
        let custom = vec![VoiceCommand {
            id: "undo".into(),
            phrase: "undo last".into(),
            action: "undo_last".into(),
            enabled: true,
        }];
        let out = apply_commands("Undo last.", &custom);
        assert_eq!(out.text, "");
        assert_eq!(
            out.matched_command.as_ref().map(|c| c.action.as_str()),
            Some("undo_last")
        );
    }
}

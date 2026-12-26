use agam_core::{AgamError, PolishStatus};

use crate::PolishRequest;

/// Maximum permitted relative length deviation (±40%) between input and LLM-refined output.
pub const MAX_LENGTH_DEVIATION_RATIO: f64 = 0.40;

/// Minimum trimmed length (in chars) for Polish mode before returning [`PolishStatus::ShortText`].
pub const MIN_POLISH_CHARS: usize = 3;

/// Maximum trimmed length (in chars) for Polish mode before returning [`PolishStatus::LongText`].
pub const MAX_POLISH_CHARS: usize = 24_000;

/// Returns `true` when `output` is non-empty and its char length stays within ±`max_ratio`
/// of `input`. Empty inputs always pass if output is empty.
pub fn within_length_guardrail(input: &str, output: &str, max_ratio: f64) -> bool {
    let in_len = input.trim().chars().count();
    let out_len = output.trim().chars().count();
    if in_len == 0 {
        return out_len == 0;
    }
    if out_len == 0 {
        return false;
    }
    let diff = (out_len as f64 - in_len as f64).abs();
    diff / (in_len as f64) <= max_ratio
}

/// Removes `<think>...</think>` blocks emitted by reasoning models such as Qwen3.
pub fn strip_thinking_tags(text: &str) -> String {
    let mut current = text.to_string();
    while let Some(start) = current.find("<think>") {
        if let Some(rel_end) = current[start..].find("</think>") {
            let end = start + rel_end + "</think>".len();
            current.replace_range(start..end, "");
        } else {
            // Unclosed thinking tag — drop from <think> to end.
            current.truncate(start);
            break;
        }
    }
    current.trim().to_string()
}

/// Validates a [`PolishRequest`] before hitting an LLM backend.
pub fn validate_polish_request(req: &PolishRequest) -> Option<PolishStatus> {
    let selected = req.selected_text.trim();
    if selected.is_empty() {
        return Some(PolishStatus::NoText);
    }
    if req.instruction.trim().is_empty() {
        return Some(PolishStatus::NoInstructions);
    }
    let char_count = selected.chars().count();
    if char_count < MIN_POLISH_CHARS {
        return Some(PolishStatus::ShortText);
    }
    if char_count > MAX_POLISH_CHARS {
        return Some(PolishStatus::LongText);
    }
    None
}

/// Maps an [`AgamError`] encountered during Polish mode to its [`PolishStatus`].
pub fn map_polish_error(err: &AgamError) -> PolishStatus {
    match err {
        AgamError::Timeout(_) => PolishStatus::Timeout,
        AgamError::Cancelled => PolishStatus::Cancelled,
        _ => PolishStatus::Error,
    }
}

/// Checks if the polished output is effectively unchanged relative to the input.
pub fn is_no_change(input: &str, output: &str) -> bool {
    input.trim() == output.trim()
}

/// Strips optional surrounding markdown code fences (e.g. ```json ... ```) from LLM output.
pub fn strip_code_fences(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.split_once('\n').map_or(rest, |(_, body)| body);
        if let Some(body) = after_lang.strip_suffix("```") {
            return body.trim().to_string();
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneProfile;
    use agam_core::AppContext;

    fn polish_req(selected: &str, instruction: &str) -> PolishRequest {
        PolishRequest {
            selected_text: selected.into(),
            instruction: instruction.into(),
            tone: ToneProfile::Neutral,
            app_context: AppContext::default(),
            timeout_ms: 2500,
        }
    }

    #[test]
    fn length_guardrail_enforces_forty_percent_band() {
        let input = "0123456789"; // 10 chars
        assert!(within_length_guardrail(input, "0123456789", 0.40));
        assert!(within_length_guardrail(input, "012345", 0.40)); // -40%
        assert!(within_length_guardrail(input, "01234567890123", 0.40)); // +40%
        assert!(!within_length_guardrail(input, "01234", 0.40)); // -50%
        assert!(!within_length_guardrail(input, "012345678901234", 0.40)); // +50%
        assert!(!within_length_guardrail(input, "", 0.40));
        assert!(within_length_guardrail("", "", 0.40));
    }

    #[test]
    fn thinking_tags_and_fences_stripped() {
        assert_eq!(
            strip_thinking_tags("<think>reasoning here</think>\nHello world."),
            "Hello world."
        );
        assert_eq!(
            strip_code_fences("```json\n{\"overview\":\"ok\"}\n```"),
            "{\"overview\":\"ok\"}"
        );
    }

    #[test]
    fn polish_validation_covers_statuses() {
        assert_eq!(
            validate_polish_request(&polish_req("", "fix")),
            Some(PolishStatus::NoText)
        );
        assert_eq!(
            validate_polish_request(&polish_req("hello world", "  ")),
            Some(PolishStatus::NoInstructions)
        );
        assert_eq!(
            validate_polish_request(&polish_req("hi", "expand")),
            Some(PolishStatus::ShortText)
        );
        let huge = "a".repeat(MAX_POLISH_CHARS + 1);
        assert_eq!(
            validate_polish_request(&polish_req(&huge, "shorten")),
            Some(PolishStatus::LongText)
        );
        assert_eq!(
            validate_polish_request(&polish_req("hello world", "fix grammar")),
            None
        );
        assert_eq!(
            map_polish_error(&AgamError::Timeout(100)),
            PolishStatus::Timeout
        );
        assert_eq!(
            map_polish_error(&AgamError::Cancelled),
            PolishStatus::Cancelled
        );
        assert_eq!(
            map_polish_error(&AgamError::Llm("boom".into())),
            PolishStatus::Error
        );
    }
}

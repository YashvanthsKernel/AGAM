pub mod casing;
pub mod commands;
pub mod dictionary;
pub mod diff;
pub mod eval;
pub mod fillers;
pub mod itn;
mod protected;
pub mod snippets;

use agam_core::{AppCategory, AppContext, Result};
use serde::{Deserialize, Serialize};

pub use casing::{capitalize_text, format_casing_and_whitespace, normalize_whitespace};
pub use commands::{apply_commands, default_voice_commands};
pub use dictionary::apply_dictionary;
pub use eval::{
    CriticalTokenReport, character_error_rate, check_critical_tokens, normalize_english,
    word_error_rate,
};
pub use fillers::{FillerConfig, remove_fillers_and_repeats};
pub use itn::{ItnConfig, normalize_itn};
pub use snippets::{expand_snippets, find_exact_snippet};

/// Custom replacement entry in the user's personal dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub id: String,
    pub phrase: String,
    pub replacement: String,
    pub case_sensitive: bool,
    pub enabled: bool,
}

/// Reusable text snippet expanded by trigger phrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: String,
    pub trigger: String,
    pub expansion: String,
    pub enabled: bool,
}

/// Spoken command definition mapped to an action identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceCommand {
    pub id: String,
    pub phrase: String,
    pub action: String,
    pub enabled: bool,
}

/// Output of deterministic text post-processing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessResult {
    pub cleaned_text: String,
    pub matched_command: Option<VoiceCommand>,
    pub applied_dictionary: Vec<String>,
    pub applied_snippets: Vec<String>,
    pub removed_fillers: u32,
}

/// Suggested dictionary entry inferred by comparing Agam's output against a user's manual edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditSuggestion {
    pub phrase: String,
    pub replacement: String,
    pub occurrences: u32,
}

/// Deterministic post-processing stage run before optional LLM refinement.
pub trait TextProcessor: Send + Sync {
    fn process(
        &self,
        raw_text: &str,
        context: &AppContext,
        dictionary: &[DictionaryEntry],
        snippets: &[Snippet],
        commands: &[VoiceCommand],
    ) -> Result<ProcessResult>;

    fn suggest_edits(&self, original_text: &str, edited_text: &str) -> Vec<EditSuggestion>;
}

/// Configurable options for [`DefaultTextProcessor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextProcessorConfig {
    pub fillers: FillerConfig,
    pub itn: ItnConfig,
    pub capitalize_sentences: bool,
    /// `Some(true)` always adds a period if missing, `Some(false)` never adds one,
    /// and `None` leaves trailing punctuation untouched.
    pub trailing_punctuation: Option<bool>,
}

impl Default for TextProcessorConfig {
    fn default() -> Self {
        Self {
            fillers: FillerConfig::default(),
            itn: ItnConfig::default(),
            capitalize_sentences: true,
            trailing_punctuation: None,
        }
    }
}

/// Standard pure-Rust deterministic text processor implementing [`TextProcessor`].
#[derive(Debug, Clone, Default)]
pub struct DefaultTextProcessor {
    pub config: TextProcessorConfig,
}

impl DefaultTextProcessor {
    pub fn new(config: TextProcessorConfig) -> Self {
        Self { config }
    }

    fn should_add_trailing_period(&self, category: AppCategory) -> bool {
        match self.config.trailing_punctuation {
            Some(v) => v,
            None => matches!(category, AppCategory::Email | AppCategory::Docs),
        }
    }
}

impl TextProcessor for DefaultTextProcessor {
    fn process(
        &self,
        raw_text: &str,
        context: &AppContext,
        dictionary: &[DictionaryEntry],
        snippets: &[Snippet],
        commands: &[VoiceCommand],
    ) -> Result<ProcessResult> {
        if raw_text.trim().is_empty() {
            return Ok(ProcessResult {
                cleaned_text: String::new(),
                matched_command: None,
                applied_dictionary: Vec::new(),
                applied_snippets: Vec::new(),
                removed_fillers: 0,
            });
        }

        // 1. Exact whole-utterance snippet trigger returns the snippet verbatim.
        if let Some(exact) = find_exact_snippet(raw_text, snippets) {
            return Ok(ProcessResult {
                cleaned_text: exact.expansion.clone(),
                matched_command: None,
                applied_dictionary: Vec::new(),
                applied_snippets: vec![exact.trigger.clone()],
                removed_fillers: 0,
            });
        }

        // 2. Spoken commands (inline formatting + custom whole-utterance commands).
        let cmd_out = apply_commands(raw_text, commands);
        let mut text = cmd_out.text;
        let matched_command = cmd_out.matched_command;

        // 3. Inline snippet expansion.
        let (snip_text, applied_snippets) = expand_snippets(&text, snippets);
        text = snip_text;

        // 4. Filler-word removal and repeated-word collapsing.
        let filler_out = remove_fillers_and_repeats(&text, self.config.fillers);
        text = filler_out.text;
        let removed_fillers = filler_out.removed_count;

        // 5. Rule-based inverse text normalization.
        text = normalize_itn(&text, self.config.itn);

        // 6. Dictionary replacements (applied after ITN/fillers so user terms always win).
        let (dict_text, applied_dictionary) = apply_dictionary(&text, dictionary);
        text = dict_text;

        // 7. Whitespace cleanup, smart capitalization, optional trailing punctuation.
        let add_period = self.should_add_trailing_period(context.category);
        let cleaned_text =
            format_casing_and_whitespace(&text, self.config.capitalize_sentences, add_period);

        Ok(ProcessResult {
            cleaned_text,
            matched_command,
            applied_dictionary,
            applied_snippets,
            removed_fillers,
        })
    }

    fn suggest_edits(&self, original_text: &str, edited_text: &str) -> Vec<EditSuggestion> {
        diff::suggest_edits(original_text, edited_text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn end_to_end_pipeline() {
        let proc = DefaultTextProcessor::default();
        let ctx = AppContext {
            app_name: "Outlook".into(),
            category: AppCategory::Email,
            ..Default::default()
        };
        let dict = vec![DictionaryEntry {
            id: "1".into(),
            phrase: "agam".into(),
            replacement: "Agam".into(),
            case_sensitive: false,
            enabled: true,
        }];
        let snippets = vec![Snippet {
            id: "s1".into(),
            trigger: "my email".into(),
            expansion: "alex@example.com".into(),
            enabled: true,
        }];

        let res = proc
            .process(
                "um, i i think agam costs twenty five dollars comma email my email",
                &ctx,
                &dict,
                &snippets,
                &[],
            )
            .expect("process");

        assert_eq!(
            res.cleaned_text,
            "I think Agam costs $25, email alex@example.com."
        );
        assert_eq!(res.removed_fillers, 2);
        assert_eq!(res.applied_dictionary, vec!["agam"]);
        assert_eq!(res.applied_snippets, vec!["my email"]);
        assert!(res.matched_command.is_none());
    }

    #[test]
    fn exact_snippet_bypass_preserves_formatting() {
        let proc = DefaultTextProcessor::default();
        let ctx = AppContext::default();
        let snippets = vec![Snippet {
            id: "sig".into(),
            trigger: "my signature".into(),
            expansion: "Best regards,\nAlex".into(),
            enabled: true,
        }];
        let res = proc
            .process("My signature!", &ctx, &[], &snippets, &[])
            .expect("process");
        assert_eq!(res.cleaned_text, "Best regards,\nAlex");
        assert_eq!(res.applied_snippets, vec!["my signature"]);
    }

    #[test]
    fn trailing_punctuation_respects_category_and_override() {
        let proc = DefaultTextProcessor::default();
        let chat = AppContext {
            category: AppCategory::Chat,
            ..Default::default()
        };
        let email = AppContext {
            category: AppCategory::Email,
            ..Default::default()
        };

        assert_eq!(
            proc.process("hello world", &chat, &[], &[], &[])
                .unwrap()
                .cleaned_text,
            "Hello world"
        );
        assert_eq!(
            proc.process("hello world", &email, &[], &[], &[])
                .unwrap()
                .cleaned_text,
            "Hello world."
        );
    }

    proptest! {
        #[test]
        fn never_panics_on_arbitrary_unicode(s in ".*") {
            let proc = DefaultTextProcessor::default();
            let ctx = AppContext::default();
            let res = proc.process(&s, &ctx, &[], &[], &[]).expect("never fails");
            // Whitespace invariant: output is always trimmed and has no triple newlines.
            prop_assert_eq!(&res.cleaned_text, res.cleaned_text.trim());
            prop_assert!(!res.cleaned_text.contains("\n\n\n"));
            // Also ensure suggest_edits never panics.
            let _ = proc.suggest_edits(&s, &res.cleaned_text);
        }

        #[test]
        fn default_pipeline_is_idempotent_on_ascii_and_unicode(
            s in "[a-zA-Z0-9 ,.!?;:\"'`\\n\\t]{0,120}"
        ) {
            let proc = DefaultTextProcessor::default();
            let ctx = AppContext::default();
            let first = proc.process(&s, &ctx, &[], &[], &[]).expect("first").cleaned_text;
            let second = proc.process(&first, &ctx, &[], &[], &[]).expect("second").cleaned_text;
            prop_assert_eq!(first, second);
        }
    }
}

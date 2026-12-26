use agam_core::{AppContext, Result};
use serde::{Deserialize, Serialize};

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

    fn suggest_edits(
        &self,
        original_text: &str,
        edited_text: &str,
    ) -> Vec<EditSuggestion>;
}

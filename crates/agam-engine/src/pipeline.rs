use agam_core::{AppCategory, AppContext};
use agam_llm::ToneProfile;
use agam_store::DictionaryEntry as StoreDictionaryEntry;
use agam_text::{DictionaryEntry as TextDictionaryEntry, Snippet};

/// Split stored dictionary entries into text-processor replacements and snippets,
/// plus hotword strings suitable for ASR biasing.
pub fn convert_dictionary_entries(
    stored: &[StoreDictionaryEntry],
) -> (Vec<TextDictionaryEntry>, Vec<Snippet>, Vec<String>) {
    let mut dict = Vec::new();
    let mut snippets = Vec::new();
    let mut hotwords = Vec::new();

    for entry in stored {
        if entry.is_snippet {
            snippets.push(Snippet {
                id: entry.phrase.clone(),
                trigger: entry.phrase.clone(),
                expansion: entry.replacement.clone(),
                enabled: true,
            });
        } else {
            dict.push(TextDictionaryEntry {
                id: entry.phrase.clone(),
                phrase: entry.phrase.clone(),
                replacement: entry.replacement.clone(),
                case_sensitive: false,
                enabled: true,
            });
            let hw = if entry.replacement.trim().is_empty() {
                entry.phrase.trim()
            } else {
                entry.replacement.trim()
            };
            if !hw.is_empty() {
                hotwords.push(hw.to_string());
            }
        }
    }

    (dict, snippets, hotwords)
}

/// Map foreground [`AppCategory`] to the default [`ToneProfile`] for LLM refinement.
pub fn tone_for_category(category: AppCategory) -> ToneProfile {
    match category {
        AppCategory::Email => ToneProfile::Professional,
        AppCategory::Chat => ToneProfile::Casual,
        AppCategory::Ide | AppCategory::Terminal => ToneProfile::Technical,
        AppCategory::Docs | AppCategory::Browser | AppCategory::Meeting | AppCategory::Other => {
            ToneProfile::Neutral
        }
    }
}

/// Return a compact fallback app name when `ctx.app_name` is empty.
pub fn normalized_app_name(ctx: &AppContext) -> String {
    let name = ctx.app_name.trim();
    if name.is_empty() {
        "Unknown".to_string()
    } else {
        name.to_string()
    }
}

/// Convert a [`agam_core::PolishStatus`] to its persisted database string.
pub fn polish_status_db_str(status: agam_core::PolishStatus) -> &'static str {
    agam_llm::prompts::polish_status_name(status)
}

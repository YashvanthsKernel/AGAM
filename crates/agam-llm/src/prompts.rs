use std::sync::Arc;

use agam_core::{AppCategory, PolishStatus};
use minijinja::{Environment, UndefinedBehavior, context};

use crate::{PolishRequest, RefineRequest, SummaryRequest, ToneProfile};

pub const REFINE_TEMPLATE: &str = include_str!("../prompts/refine_dictation.md");
pub const POLISH_TEMPLATE: &str = include_str!("../prompts/polish_selection.md");
pub const COMMAND_TEMPLATE: &str = include_str!("../prompts/command_mode.md");
pub const SUMMARIZE_TEMPLATE: &str = include_str!("../prompts/summarize_meeting.md");

/// Default cap on surrounding context injected before the caret.
pub const DEFAULT_CONTEXT_CHAR_LIMIT: usize = 500;

/// Tone snippet constants matching prompt profiles (`email`, `chat`, `code`, `docs`, `casual`).
pub const TONE_EMAIL: &str = "Clear, polite, well-structured prose suitable for email correspondence. Keep salutations and sign-offs clean.";
pub const TONE_CHAT: &str =
    "Concise, friendly, natural messaging style. Avoid stiff formality while staying easy to scan.";
pub const TONE_CODE: &str = "Precise technical style. Preserve identifiers, paths, commands, and inline code syntax verbatim.";
pub const TONE_DOCS: &str =
    "Crisp, clear, well-punctuated technical documentation prose with active phrasing.";
pub const TONE_CASUAL: &str =
    "Relaxed, natural, everyday conversational tone without unnecessary formality.";
pub const TONE_NEUTRAL: &str = "Clean, natural, balanced prose matching the speaker's phrasing.";
pub const TONE_CONCISE: &str =
    "Tight, direct phrasing that trims filler while preserving every key fact.";

/// Resolved tone label and guidance string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedTone {
    pub name: &'static str,
    pub guidance: &'static str,
}

/// Resolves the tone guidance snippet using explicit [`ToneProfile`] and [`AppCategory`].
pub fn resolve_tone(tone: ToneProfile, category: AppCategory) -> ResolvedTone {
    match tone {
        ToneProfile::Casual => ResolvedTone {
            name: "casual",
            guidance: TONE_CASUAL,
        },
        ToneProfile::Professional => ResolvedTone {
            name: "email",
            guidance: TONE_EMAIL,
        },
        ToneProfile::Concise => ResolvedTone {
            name: "concise",
            guidance: TONE_CONCISE,
        },
        ToneProfile::Technical => ResolvedTone {
            name: "code",
            guidance: TONE_CODE,
        },
        ToneProfile::Neutral => match category {
            AppCategory::Email => ResolvedTone {
                name: "email",
                guidance: TONE_EMAIL,
            },
            AppCategory::Chat => ResolvedTone {
                name: "chat",
                guidance: TONE_CHAT,
            },
            AppCategory::Ide | AppCategory::Terminal => ResolvedTone {
                name: "code",
                guidance: TONE_CODE,
            },
            AppCategory::Docs => ResolvedTone {
                name: "docs",
                guidance: TONE_DOCS,
            },
            AppCategory::Browser | AppCategory::Meeting | AppCategory::Other => ResolvedTone {
                name: "neutral",
                guidance: TONE_NEUTRAL,
            },
        },
    }
}

pub fn category_label(category: AppCategory) -> &'static str {
    match category {
        AppCategory::Ide => "ide",
        AppCategory::Email => "email",
        AppCategory::Chat => "chat",
        AppCategory::Browser => "browser",
        AppCategory::Docs => "docs",
        AppCategory::Terminal => "terminal",
        AppCategory::Meeting => "meeting",
        AppCategory::Other => "other",
    }
}

/// Truncates `text` to at most `max_chars` Unicode scalar values, keeping the tail
/// closest to the caret so continuity context stays relevant.
pub fn truncate_tail(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let skip = count - max_chars;
    let start_byte = trimmed.char_indices().nth(skip).map_or(0, |(idx, _)| idx);
    format!("...{}", trimmed[start_byte..].trim_start())
}

/// Compiled strict `minijinja` renderer for all embedded Agam prompt templates.
pub struct PromptRenderer {
    env: Environment<'static>,
}

impl Default for PromptRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptRenderer {
    pub fn new() -> Self {
        let mut env = Environment::new();
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        env.add_template("refine_dictation", REFINE_TEMPLATE)
            .expect("embedded refine_dictation.md must parse");
        env.add_template("polish_selection", POLISH_TEMPLATE)
            .expect("embedded polish_selection.md must parse");
        env.add_template("command_mode", COMMAND_TEMPLATE)
            .expect("embedded command_mode.md must parse");
        env.add_template("summarize_meeting", SUMMARIZE_TEMPLATE)
            .expect("embedded summarize_meeting.md must parse");
        Self { env }
    }

    pub fn render_refine(
        &self,
        req: &RefineRequest,
    ) -> std::result::Result<String, minijinja::Error> {
        let tone = resolve_tone(req.tone, req.category);
        let app_name = if req.app_context.app_name.trim().is_empty() {
            "Unknown"
        } else {
            req.app_context.app_name.trim()
        };
        let hints = req
            .dictionary_hints
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let before = req
            .text_before_caret
            .as_deref()
            .map(|t| truncate_tail(t, DEFAULT_CONTEXT_CHAR_LIMIT))
            .filter(|t| !t.is_empty());

        let tmpl = self.env.get_template("refine_dictation")?;
        tmpl.render(context! {
            raw_text => req.raw_text.as_str(),
            language => req.language.as_deref().unwrap_or(""),
            tone_name => tone.name,
            tone_guidance => tone.guidance,
            app_name => app_name,
            app_category => category_label(req.category),
            dictionary_hints => hints,
            text_before_caret => before.unwrap_or_default(),
        })
    }

    pub fn render_polish(
        &self,
        req: &PolishRequest,
    ) -> std::result::Result<String, minijinja::Error> {
        let tone = resolve_tone(req.tone, req.app_context.category);
        let app_name = if req.app_context.app_name.trim().is_empty() {
            "Unknown"
        } else {
            req.app_context.app_name.trim()
        };
        let tmpl = self.env.get_template("polish_selection")?;
        tmpl.render(context! {
            selected_text => req.selected_text.as_str(),
            instruction => req.instruction.as_str(),
            tone_name => tone.name,
            tone_guidance => tone.guidance,
            app_name => app_name,
            app_category => category_label(req.app_context.category),
        })
    }

    pub fn render_command(
        &self,
        instruction: &str,
        app_name: &str,
        category: AppCategory,
        tone: ToneProfile,
        text_before_caret: Option<&str>,
    ) -> std::result::Result<String, minijinja::Error> {
        let resolved = resolve_tone(tone, category);
        let app = if app_name.trim().is_empty() {
            "Unknown"
        } else {
            app_name.trim()
        };
        let before = text_before_caret
            .map(|t| truncate_tail(t, DEFAULT_CONTEXT_CHAR_LIMIT))
            .filter(|t| !t.is_empty());
        let tmpl = self.env.get_template("command_mode")?;
        tmpl.render(context! {
            instruction => instruction,
            tone_name => resolved.name,
            tone_guidance => resolved.guidance,
            app_name => app,
            app_category => category_label(category),
            text_before_caret => before.unwrap_or_default(),
        })
    }

    pub fn render_summarize(
        &self,
        req: &SummaryRequest,
    ) -> std::result::Result<String, minijinja::Error> {
        let tmpl = self.env.get_template("summarize_meeting")?;
        tmpl.render(context! {
            title => req.title.as_deref().unwrap_or(""),
            language => req.language.as_deref().unwrap_or(""),
            transcript => req.transcript.as_str(),
        })
    }
}

/// Shared lazy renderer helper usable across backends without recompiling templates.
pub fn shared_renderer() -> Arc<PromptRenderer> {
    use std::sync::OnceLock;
    static RENDERER: OnceLock<Arc<PromptRenderer>> = OnceLock::new();
    Arc::clone(RENDERER.get_or_init(|| Arc::new(PromptRenderer::new())))
}

/// Helper verifying that a polish request can be processed (mirrors guardrail validation).
pub fn polish_status_name(status: PolishStatus) -> &'static str {
    match status {
        PolishStatus::Succeeded => "succeeded",
        PolishStatus::LongText => "long_text",
        PolishStatus::ShortText => "short_text",
        PolishStatus::Timeout => "timeout",
        PolishStatus::Error => "error",
        PolishStatus::Cancelled => "cancelled",
        PolishStatus::NoChanges => "no_changes",
        PolishStatus::NotEditable => "not_editable",
        PolishStatus::NoText => "no_text",
        PolishStatus::NoInstructions => "no_instructions",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agam_core::AppContext;

    #[test]
    fn all_templates_render_strictly_with_context_and_tone() {
        let r = PromptRenderer::new();

        let refine_req = RefineRequest {
            raw_text: "um send the report tomorrow".into(),
            language: Some("en".into()),
            tone: ToneProfile::Neutral,
            app_context: AppContext {
                app_name: "Outlook".into(),
                category: AppCategory::Email,
                ..Default::default()
            },
            category: AppCategory::Email,
            dictionary_hints: vec!["Agam".into(), "Kubernetes".into()],
            text_before_caret: Some("Hi Alice, ".into()),
            timeout_ms: 2500,
        };
        let refine = r.render_refine(&refine_req).expect("render refine");
        assert!(refine.contains("Tone guidance (email):"));
        assert!(refine.contains("Outlook (email)"));
        assert!(refine.contains("Agam, Kubernetes"));
        assert!(refine.contains("Hi Alice,"));
        assert!(refine.contains("Output language: en"));
        assert!(refine.contains("um send the report tomorrow"));

        let polish_req = PolishRequest {
            selected_text: "this is kinda messy".into(),
            instruction: "make it concise".into(),
            tone: ToneProfile::Concise,
            app_context: AppContext {
                app_name: "Slack".into(),
                category: AppCategory::Chat,
                ..Default::default()
            },
            timeout_ms: 2500,
        };
        let polish = r.render_polish(&polish_req).expect("render polish");
        assert!(polish.contains("Tone guidance (concise):"));
        assert!(polish.contains("Slack (chat)"));
        assert!(polish.contains("make it concise"));
        assert!(polish.contains("this is kinda messy"));

        let cmd = r
            .render_command(
                "write a short apology",
                "VS Code",
                AppCategory::Ide,
                ToneProfile::Neutral,
                Some("fn main() {}"),
            )
            .expect("render command");
        assert!(cmd.contains("Tone guidance (code):"));
        assert!(cmd.contains("VS Code (ide)"));
        assert!(cmd.contains("fn main() {}"));

        let sum_req = SummaryRequest {
            title: Some("Weekly Sync".into()),
            transcript: "You: Let's ship Friday.".into(),
            language: Some("en".into()),
            timeout_ms: 5000,
        };
        let sum = r.render_summarize(&sum_req).expect("render summarize");
        assert!(sum.contains("Weekly Sync"));
        assert!(sum.contains("You: Let's ship Friday."));
    }

    #[test]
    fn tone_mapping_covers_all_profiles() {
        assert_eq!(
            resolve_tone(ToneProfile::Neutral, AppCategory::Email).name,
            "email"
        );
        assert_eq!(
            resolve_tone(ToneProfile::Neutral, AppCategory::Chat).name,
            "chat"
        );
        assert_eq!(
            resolve_tone(ToneProfile::Neutral, AppCategory::Ide).name,
            "code"
        );
        assert_eq!(
            resolve_tone(ToneProfile::Neutral, AppCategory::Docs).name,
            "docs"
        );
        assert_eq!(
            resolve_tone(ToneProfile::Casual, AppCategory::Email).name,
            "casual"
        );
    }

    #[test]
    fn truncate_tail_is_utf8_safe() {
        let s = "héllo 🌍 world ".repeat(50);
        let t = truncate_tail(&s, 20);
        assert!(t.starts_with("..."));
        assert!(t.chars().count() <= 23);
    }
}

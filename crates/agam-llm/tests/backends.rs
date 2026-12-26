use std::sync::Arc;
use std::time::Duration;

use agam_core::{AppCategory, AppContext, LlmConfig, PolishStatus};
use agam_llm::guardrails::MAX_POLISH_CHARS;
use agam_llm::{
    ApiKeyProvider, GeminiRefiner, OllamaRefiner, OpenAiCompatRefiner, PolishRequest,
    RefineRequest, Refiner, RefinerRegistry, SummaryRequest, ToneProfile,
};
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sample_refine(text: &str, timeout_ms: u64) -> RefineRequest {
    RefineRequest {
        raw_text: text.into(),
        language: Some("en".into()),
        tone: ToneProfile::Neutral,
        app_context: AppContext {
            app_name: "VS Code".into(),
            category: AppCategory::Ide,
            ..Default::default()
        },
        category: AppCategory::Ide,
        dictionary_hints: vec!["Agam".into()],
        text_before_caret: Some("fn main() {".into()),
        timeout_ms,
    }
}

fn sample_polish(selected: &str, instruction: &str, timeout_ms: u64) -> PolishRequest {
    PolishRequest {
        selected_text: selected.into(),
        instruction: instruction.into(),
        tone: ToneProfile::Concise,
        app_context: AppContext {
            app_name: "Slack".into(),
            category: AppCategory::Chat,
            ..Default::default()
        },
        timeout_ms,
    }
}

fn static_key(key: &'static str) -> ApiKeyProvider {
    Arc::new(move |_| Some(key.to_string()))
}

#[tokio::test]
async fn registry_hotswap_and_defaults() {
    let cfg = LlmConfig::default();
    let reg = RefinerRegistry::from_config(&cfg, None);
    assert_eq!(reg.active_id(), "rules");
    let ids = reg.list();
    assert!(ids.contains(&"rules".to_string()));
    assert!(ids.contains(&"off".to_string()));
    assert!(ids.contains(&"ollama".to_string()));
    assert!(ids.contains(&"openai_compat".to_string()));
    assert!(ids.contains(&"gemini".to_string()));

    reg.switch("off").expect("switch to off");
    assert_eq!(reg.active_id(), "off");
    let res = reg
        .active()
        .refine(&sample_refine("raw  text", 1000))
        .await
        .unwrap();
    assert_eq!(res.text, "raw  text");
    assert_eq!(res.engine, "off");

    assert!(reg.switch("does_not_exist").is_err());

    // Rules polish returns NoChanges for valid text and specific statuses for invalid text.
    reg.switch("rules").expect("switch to rules");
    let p_ok = reg
        .active()
        .polish(&sample_polish("hello world", "make formal", 1000))
        .await
        .unwrap();
    assert_eq!(p_ok.status, PolishStatus::NoChanges);
    let p_empty = reg
        .active()
        .polish(&sample_polish("", "fix", 1000))
        .await
        .unwrap();
    assert_eq!(p_empty.status, PolishStatus::NoText);
}

#[tokio::test]
async fn ollama_refine_polish_and_summarize_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": []})))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "message": { "role": "assistant", "content": "<think>ok</think>Hello, world!" }
        })))
        .mount(&server)
        .await;

    let ollama = OllamaRefiner::with_endpoint(server.uri(), "qwen3:4b-instruct-q4_K_M");
    assert!(ollama.is_available().await);

    let r = ollama
        .refine(&sample_refine("hello world!", 2000))
        .await
        .unwrap();
    assert_eq!(r.text, "Hello, world!");
    assert!(!r.used_fallback);
    assert_eq!(r.engine, "ollama");

    let p = ollama
        .polish(&sample_polish("hello world", "punctuate", 2000))
        .await
        .unwrap();
    assert_eq!(p.status, PolishStatus::Succeeded);
    assert_eq!(p.text, "Hello, world!");
}

#[tokio::test]
async fn ollama_length_guardrail_error_malformed_and_timeout() {
    // 1. ±40% length guardrail triggers fallback
    let server_long = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "message": { "content": "This response is way way way too long compared to the short input text!" }
        })))
        .mount(&server_long)
        .await;
    let ollama_long = OllamaRefiner::with_endpoint(server_long.uri(), "qwen3:4b-instruct-q4_K_M");
    let r = ollama_long
        .refine(&sample_refine("hello world", 2000))
        .await
        .unwrap();
    assert!(r.used_fallback);
    assert_eq!(r.text, "hello world");

    // 2. HTTP 500 -> refine falls back, polish reports Error
    let server_err = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
        .mount(&server_err)
        .await;
    let ollama_err = OllamaRefiner::with_endpoint(server_err.uri(), "m");
    let r = ollama_err
        .refine(&sample_refine("keep this text", 2000))
        .await
        .unwrap();
    assert!(r.used_fallback);
    assert_eq!(r.text, "keep this text");
    let p = ollama_err
        .polish(&sample_polish("keep this text", "rewrite", 2000))
        .await
        .unwrap();
    assert_eq!(p.status, PolishStatus::Error);

    // 3. Malformed JSON -> refine falls back, polish reports Error
    let server_bad = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{not json"))
        .mount(&server_bad)
        .await;
    let ollama_bad = OllamaRefiner::with_endpoint(server_bad.uri(), "m");
    let r = ollama_bad
        .refine(&sample_refine("keep this text", 2000))
        .await
        .unwrap();
    assert!(r.used_fallback);
    assert_eq!(r.text, "keep this text");
    let p = ollama_bad
        .polish(&sample_polish("keep this text", "rewrite", 2000))
        .await
        .unwrap();
    assert_eq!(p.status, PolishStatus::Error);

    // 4. Hard timeout -> refine falls back, polish reports Timeout
    let server_slow = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(json!({"message": {"content": "too late"}})),
        )
        .mount(&server_slow)
        .await;
    let ollama_slow = OllamaRefiner::with_endpoint(server_slow.uri(), "m");
    let r = ollama_slow
        .refine(&sample_refine("hello world", 100))
        .await
        .unwrap();
    assert!(r.used_fallback);
    assert_eq!(r.text, "hello world");
    let p = ollama_slow
        .polish(&sample_polish("hello world", "polish", 100))
        .await
        .unwrap();
    assert_eq!(p.status, PolishStatus::Timeout);
}

#[tokio::test]
async fn openai_compat_success_auth_and_summary_json() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer test-secret-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "```json\n{\"overview\":\"Ship Friday.\",\"key_points\":[\"Tests green\"],\"action_items\":[\"Alice: tag release\"]}\n```"
                }
            }]
        })))
        .mount(&server)
        .await;

    let client = OpenAiCompatRefiner::with_id(
        "openai_compat",
        &server.uri(),
        "gpt-4o-mini",
        Some(static_key("test-secret-key")),
    );
    assert!(client.is_available().await);

    let sum = client
        .summarize(&SummaryRequest {
            title: Some("Release Sync".into()),
            transcript: "Alice: Let's ship Friday.".into(),
            language: Some("en".into()),
            timeout_ms: 2000,
        })
        .await
        .unwrap();
    assert_eq!(sum.overview, "Ship Friday.");
    assert_eq!(sum.key_points, vec!["Tests green"]);
    assert_eq!(sum.action_items, vec!["Alice: tag release"]);
    assert_eq!(sum.engine, "openai_compat");
}

#[tokio::test]
async fn openai_compat_handles_500_and_polish_status_variants() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let client = OpenAiCompatRefiner::with_id(
        "openai_compat",
        &format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        Some(static_key("k")),
    );
    assert_eq!(
        client
            .polish(&sample_polish("", "fix", 1000))
            .await
            .unwrap()
            .status,
        PolishStatus::NoText
    );
    assert_eq!(
        client
            .polish(&sample_polish("hello world", " ", 1000))
            .await
            .unwrap()
            .status,
        PolishStatus::NoInstructions
    );
    assert_eq!(
        client
            .polish(&sample_polish("hi", "expand", 1000))
            .await
            .unwrap()
            .status,
        PolishStatus::ShortText
    );
    let too_long = "x".repeat(MAX_POLISH_CHARS + 1);
    assert_eq!(
        client
            .polish(&sample_polish(&too_long, "shorten", 1000))
            .await
            .unwrap()
            .status,
        PolishStatus::LongText
    );
    assert_eq!(
        client
            .polish(&sample_polish("valid text here", "fix grammar", 1000))
            .await
            .unwrap()
            .status,
        PolishStatus::Error
    );
}

#[tokio::test]
async fn gemini_generate_content_success_and_no_changes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .and(header("x-goog-api-key", "gem-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": {
                    "parts": [{ "text": "Hello, Gemini!" }]
                }
            }]
        })))
        .mount(&server)
        .await;

    let gemini = GeminiRefiner::with_base_url(
        server.uri(),
        "gemini-2.5-flash",
        Some(static_key("gem-key")),
    );
    assert!(gemini.is_available().await);

    let r = gemini
        .refine(&sample_refine("hello gemini!", 2000))
        .await
        .unwrap();
    assert_eq!(r.text, "Hello, Gemini!");
    assert!(!r.used_fallback);
    assert_eq!(r.engine, "gemini");

    let p_same = gemini
        .polish(&sample_polish("Hello, Gemini!", "clean up", 2000))
        .await
        .unwrap();
    assert_eq!(p_same.status, PolishStatus::NoChanges);

    let p_changed = gemini
        .polish(&sample_polish("hello gemini", "capitalize", 2000))
        .await
        .unwrap();
    assert_eq!(p_changed.status, PolishStatus::Succeeded);
    assert_eq!(p_changed.text, "Hello, Gemini!");
}

#[tokio::test]
async fn gemini_missing_key_falls_back_gracefully() {
    let provider: ApiKeyProvider = Arc::new(|_| None);
    let gemini =
        GeminiRefiner::with_base_url("http://127.0.0.1:9", "gemini-2.5-flash", Some(provider));
    let r = gemini
        .refine(&sample_refine("hello world", 500))
        .await
        .unwrap();
    assert!(r.used_fallback);
    assert_eq!(r.text, "hello world");
}

//! AI refinement of transcripts. Any failure falls back to the deterministic text.

use std::time::Duration;

use crate::{logging::text_shape, prompt};
#[cfg(test)]
mod contract;
mod fidelity;

#[derive(Debug, PartialEq)]
pub enum RefineError {
  MissingKey,
  ContextLimit,
  Http(u16),
  Network,
  Malformed,
  Empty,
  Rejected,
  /// No local model selected.
  NoModel,
  NotConfigured,
  /// The local server is not installed, not local, or did not start.
  NotRunning,
}

impl std::fmt::Display for RefineError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      RefineError::ContextLimit => write!(f, "the transcript exceeds the local model's context window"),
      RefineError::MissingKey => write!(f, "missing API key"),
      RefineError::Http(code) => write!(f, "HTTP {code}"),
      RefineError::Network => write!(f, "network error or timeout"),
      RefineError::Malformed => write!(f, "malformed response"),
      RefineError::Empty => write!(f, "response had no content"),
      RefineError::Rejected => write!(f, "response rejected by validation"),
      RefineError::NoModel => write!(f, "no model selected"),
      RefineError::NotConfigured => write!(f, "set the URL and model in AI refinement settings"),
      RefineError::NotRunning => write!(f, "local server not running"),
    }
  }
}

/// Pulls the assistant text out of an OpenAI-compatible chat completion body.
/// A successful HTTP response without real content is an error, never `{}`.
pub fn extract_completion_text(body: &str) -> Result<String, RefineError> {
  let v: serde_json::Value = serde_json::from_str(body).map_err(|_| RefineError::Malformed)?;
  let choice = &v["choices"][0];
  if choice["finish_reason"]
    .as_str()
    .is_some_and(|r| !matches!(r, "stop" | "end_turn" | "eos"))
  {
    return Err(RefineError::Rejected);
  }
  message_text(&choice["message"])
}

/// Ollama's native chat reply.
pub fn extract_ollama_chat_text(body: &str) -> Result<String, RefineError> {
  let v: serde_json::Value = serde_json::from_str(body).map_err(|_| RefineError::Malformed)?;
  if v["done"].as_bool() == Some(false) || v["done_reason"].as_str().is_some_and(|r| r != "stop") {
    return Err(RefineError::Rejected);
  }
  message_text(&v["message"])
}

fn message_text(message: &serde_json::Value) -> Result<String, RefineError> {
  if message["role"].as_str().is_some_and(|r| r != "assistant")
    || !message["function_call"].is_null()
    || message["tool_calls"].as_array().is_some_and(|calls| !calls.is_empty())
    || message["refusal"].as_str().is_some_and(|s| !s.is_empty())
  {
    return Err(RefineError::Rejected);
  }
  let mut trimmed = message["content"].as_str().ok_or(RefineError::Malformed)?.trim();
  // Only leading reasoning blocks are provider metadata. Never forward unfinished reasoning.
  while let Some(rest) = trimmed.strip_prefix("<think>") {
    trimmed = rest
      .split_once("</think>")
      .ok_or(RefineError::Malformed)?
      .1
      .trim_start();
  }
  if trimmed.is_empty() || matches!(trimmed, "{}" | "[]" | "null") {
    return Err(RefineError::Empty);
  }
  Ok(trimmed.to_string())
}

fn validate_refined(refined: &str, input: &str, code: bool) -> Result<String, RefineError> {
  if refined.trim().is_empty() {
    return Err(RefineError::Empty);
  }
  if !fidelity::faithful(input, refined, code) {
    return Err(RefineError::Rejected);
  }
  Ok(refined.to_owned())
}

/// OpenAI-compatible chat completion providers used for refinement.
#[derive(Debug, Clone, Copy)]
pub struct RefineProvider {
  pub id: &'static str,
  pub name: &'static str,
  pub chat_url: &'static str,
  pub models_url: &'static str,
  /// Secret name in the OS credential store.
  pub secret: &'static str,
  /// Development-only `.env` variable.
  pub env: &'static str,
  /// Set for local servers: no key, loopback only, URLs resolved at call time.
  pub local: Option<crate::local_llm::LocalApp>,
}

pub const PROVIDERS: &[RefineProvider] = &[
  RefineProvider {
    id: "openrouter",
    name: "OpenRouter",
    chat_url: "https://openrouter.ai/api/v1/chat/completions",
    models_url: "https://openrouter.ai/api/v1/models",
    secret: crate::credentials::names::OPENROUTER,
    env: "OPENROUTER_API_KEY",
    local: None,
  },
  RefineProvider {
    id: "ollama",
    name: "Ollama",
    chat_url: "",
    models_url: "",
    secret: "",
    env: "",
    local: Some(crate::local_llm::LocalApp::Ollama),
  },
  RefineProvider {
    id: "lmstudio",
    name: "LM Studio",
    chat_url: "",
    models_url: "",
    secret: "",
    env: "",
    local: Some(crate::local_llm::LocalApp::LmStudio),
  },
  RefineProvider {
    id: "custom",
    name: "Custom",
    chat_url: "",
    models_url: "",
    secret: "",
    env: "",
    local: None,
  },
];

pub fn provider(id: &str) -> Option<&'static RefineProvider> {
  PROVIDERS.iter().find(|p| p.id == id)
}

/// One refinement call.
pub struct Request<'a> {
  /// Formatted transcript; may contain snippet placeholders.
  pub text: &'a str,
  /// Preferred spellings from the user's dictionary.
  pub vocabulary: &'a [String],
  /// Text already in the field before the caret (context awareness). Never stored.
  pub context: Option<&'a str>,
  /// The text goes to a code editor or terminal.
  pub code: bool,
  pub timeout: Duration,
}

fn messages(req: &Request<'_>) -> serde_json::Value {
  prompt::messages(req.text, req.vocabulary, req.context, req.code)
}

async fn call_chat(url: &str, key: Option<&str>, model: &str, req: &Request<'_>) -> Result<String, RefineError> {
  let body = serde_json::json!({ "model": model, "messages": messages(req) });
  let client = crate::custom::client(req.timeout).map_err(|_| RefineError::Network)?;
  let mut request = client.post(url).header("X-Title", "Dictation HUD").json(&body);
  if let Some(key) = key {
    request = request.bearer_auth(key);
  }
  let resp = request.send().await.map_err(|_| RefineError::Network)?;
  let status = resp.status();
  let text_body = resp.text().await.map_err(|_| RefineError::Network)?;
  if !status.is_success() {
    return Err(RefineError::Http(status.as_u16()));
  }
  extract_completion_text(&text_body)
}

async fn post_json(url: String, body: serde_json::Value, timeout: Duration) -> Result<String, RefineError> {
  let client = reqwest::Client::builder()
    .timeout(timeout)
    .build()
    .map_err(|_| RefineError::Network)?;
  let resp = client
    .post(url)
    .json(&body)
    .send()
    .await
    .map_err(|_| RefineError::Network)?;
  let status = resp.status();
  let text = resp.text().await.map_err(|_| RefineError::Network)?;
  if !status.is_success() {
    if matches!(status.as_u16(), 400 | 413 | 422) {
      let message = text.to_ascii_lowercase();
      if ["context length", "context window", "context size", "n_ctx"]
        .iter()
        .any(|hint| message.contains(hint))
      {
        return Err(RefineError::ContextLimit);
      }
    }
    return Err(RefineError::Http(status.as_u16()));
  }
  Ok(text)
}

async fn call_local(app: crate::local_llm::LocalApp, model: &str, req: &Request<'_>) -> Result<String, RefineError> {
  use crate::local_llm::{detect::SystemProbe, server};
  let base = server::ensure_running(app, &SystemProbe)
    .await
    .map_err(|_| RefineError::NotRunning)?;
  let thinking = server::thinking(app, &base, model).await;
  local_chat(app, &base, model, req, thinking).await
}

async fn local_chat(
  app: crate::local_llm::LocalApp,
  base: &str,
  model: &str,
  req: &Request<'_>,
  thinking: bool,
) -> Result<String, RefineError> {
  use crate::local_llm::LocalApp;
  let messages = prompt::local_messages(req.text, req.vocabulary, req.context, req.code);
  match app {
    LocalApp::Ollama => {
      let mut body = serde_json::json!({
        "model": model, "messages": messages, "stream": false, "keep_alive": "10m"
      });
      if thinking {
        body["think"] = serde_json::json!(false);
      }
      extract_ollama_chat_text(&post_json(format!("{base}/api/chat"), body, req.timeout).await?)
    }
    LocalApp::LmStudio => {
      let mut body = serde_json::json!({ "model": model, "messages": messages, "stream": false });
      if thinking {
        body["reasoning_effort"] = serde_json::json!("none");
      }
      extract_completion_text(&post_json(format!("{base}/v1/chat/completions"), body, req.timeout).await?)
    }
  }
}

/// Live dictation waits at most this long before pasting the formatted text instead.
pub const LIVE_TIMEOUT: Duration = Duration::from_secs(8);
/// An explicit retry from History has no paste waiting on it.
pub const RETRY_TIMEOUT: Duration = Duration::from_secs(30);
/// A manual local retry can load the model from disk before inference starts.
pub const LOCAL_RETRY_TIMEOUT: Duration = Duration::from_secs(120);
/// Local models may still be loading when dictation ends.
pub const LOCAL_LIVE_TIMEOUT: Duration = Duration::from_secs(15);

/// Final text for live delivery and History. Restore protected snippets only after validation.
pub fn finish(result: Result<String, RefineError>, expansions: &[String], formatted: &str) -> (String, &'static str) {
  if let Ok(candidate) = result {
    if let Ok(text) = crate::textproc::finish(&candidate, expansions) {
      return (text, "ok");
    }
    tracing::warn!("refinement altered a snippet placeholder; using formatted text");
  }
  (formatted.to_owned(), "failed")
}

/// Refines `text` with the given provider, key, and model. Returns the provider error on
/// failure so the caller can fall back to deterministic text.
pub async fn refine(
  p: &RefineProvider,
  key: Option<String>,
  model: &str,
  req: &Request<'_>,
  custom: Option<&crate::custom::Connection>,
) -> Result<String, RefineError> {
  let text = req.text;
  let started = std::time::Instant::now();
  let call = match p.local {
    Some(app) => {
      if model.trim().is_empty() {
        return Err(RefineError::NoModel);
      }
      // The whole local call, including a server start, shares one deadline.
      tokio::time::timeout(req.timeout, call_local(app, model, req))
        .await
        .unwrap_or(Err(RefineError::Network))
    }
    None if p.id == "custom" => {
      let config = custom.ok_or(RefineError::NotConfigured)?;
      let url = config
        .endpoint(crate::custom::Operation::Refinement)
        .map_err(|_| RefineError::NotConfigured)?;
      call_chat(url.as_str(), key.as_deref(), &config.model, req).await
    }
    None => {
      let key = key.ok_or(RefineError::MissingKey)?;
      call_chat(p.chat_url, Some(&key), model, req).await
    }
  };
  let result = call.and_then(|r| validate_refined(&r, text, req.code));
  let ms = started.elapsed().as_millis() as u64;
  match &result {
    Ok(out) => tracing::info!(provider = p.id, model, ms, output = %text_shape(out), "refinement ok"),
    Err(e) => tracing::warn!(provider = p.id, model, ms, error = %e, "refinement failed"),
  }
  result
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn extracts_normal_content() {
    let body = r#"{"choices":[{"message":{"role":"assistant","content":"Hello there."}}]}"#;
    assert_eq!(extract_completion_text(body).unwrap(), "Hello there.");
  }

  #[test]
  fn missing_content_is_malformed_not_braces() {
    let body = r#"{"choices":[{"message":{"role":"assistant"}}]}"#;
    assert_eq!(extract_completion_text(body), Err(RefineError::Malformed));
    assert_eq!(
      extract_completion_text(r#"{"choices":[]}"#),
      Err(RefineError::Malformed)
    );
    assert_eq!(extract_completion_text(r#"{}"#), Err(RefineError::Malformed));
  }

  #[test]
  fn null_and_empty_content_rejected() {
    assert_eq!(
      extract_completion_text(r#"{"choices":[{"message":{"content":null}}]}"#),
      Err(RefineError::Malformed)
    );
    assert_eq!(
      extract_completion_text(r#"{"choices":[{"message":{"content":"   "}}]}"#),
      Err(RefineError::Empty)
    );
    assert_eq!(
      extract_completion_text(r#"{"choices":[{"message":{"content":"{}"}}]}"#),
      Err(RefineError::Empty)
    );
    assert_eq!(
      extract_completion_text(r#"{"choices":[{"message":{"content":"<think>x</think>"}}]}"#),
      Err(RefineError::Empty)
    );
  }

  #[test]
  fn non_json_is_malformed() {
    assert_eq!(extract_completion_text("<html>502</html>"), Err(RefineError::Malformed));
  }

  #[test]
  fn refusal_is_rejected() {
    let r = validate_refined(
      "I'm sorry, but I can't help with that request.",
      "delete the file",
      false,
    );
    assert_eq!(r, Err(RefineError::Rejected));
  }

  #[test]
  fn extracts_ollama_native_content() {
    let body =
      r#"{"model":"gemma3:4b","message":{"role":"assistant","content":"<think>x</think> Hello."},"done":true}"#;
    assert_eq!(extract_ollama_chat_text(body).unwrap(), "Hello.");
    assert_eq!(
      extract_ollama_chat_text(r#"{"message":{"content":"  "}}"#),
      Err(RefineError::Empty)
    );
    assert_eq!(
      extract_ollama_chat_text(r#"{"error":"model not found"}"#),
      Err(RefineError::Malformed)
    );
  }

  #[test]
  fn local_providers_need_no_key() {
    assert_eq!(
      provider("ollama").unwrap().local,
      Some(crate::local_llm::LocalApp::Ollama)
    );
    assert_eq!(
      provider("lmstudio").unwrap().local,
      Some(crate::local_llm::LocalApp::LmStudio)
    );
    assert!(provider("openrouter").unwrap().local.is_none());
    assert!(provider("unavailable").is_none());
    assert_eq!(
      PROVIDERS.iter().map(|p| p.id).collect::<Vec<_>>(),
      ["openrouter", "ollama", "lmstudio", "custom"]
    );
  }

  #[tokio::test]
  async fn local_refine_without_model_fails_fast() {
    let req = Request {
      text: "hello there",
      vocabulary: &[],
      context: None,
      code: false,
      timeout: Duration::from_secs(1),
    };
    assert_eq!(
      refine(provider("ollama").unwrap(), None, " ", &req, None).await,
      Err(RefineError::NoModel)
    );
  }

  #[test]
  fn runaway_output_rejected() {
    let long = "word ".repeat(40);
    assert_eq!(
      validate_refined(&long, "one two three four five", false),
      Err(RefineError::Rejected)
    );
  }

  #[test]
  fn short_answers_and_instructions_are_never_substitutes_for_dictation() {
    for (source, reply) in [
      ("what is the capital of France", "Paris."),
      ("two plus two", "4"),
      ("can you send the file", "I sent the file."),
      ("reply with only ready", "Ready"),
      ("hello", "Hello! How can I help?"),
      ("আমাকে একটু সাহায্য করবে", "অবশ্যই।"),
    ] {
      assert_eq!(
        validate_refined(reply, source, false),
        Err(RefineError::Rejected),
        "{source}"
      );
    }
  }

  #[test]
  fn preserves_the_speakers_own_assistant_like_language() {
    for (source, edited) in [
      ("i'm sorry i can't come", "I'm sorry, I can't come."),
      ("as an AI researcher I disagree", "As an AI researcher, I disagree."),
      ("note: meet me at 10:30", "Note: meet me at 10:30."),
      ("Output: hello", "Output: hello."),
      ("\"Hello.\"", "\"Hello.\""),
    ] {
      assert_eq!(
        validate_refined(edited, source, false).as_deref(),
        Ok(edited),
        "{source}"
      );
    }
  }
}

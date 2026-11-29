//! OpenRouter's dedicated batch transcription API and its public transcription catalog.
use std::collections::HashSet;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use super::custom::{batch_languages, spawn_batch};
use super::deepgram::KeySource;
use super::{ModelInfo, ProviderDescriptor, ProviderError, StreamCtx, SttAdapter, SttOptions};

const MODELS: &str = "https://openrouter.ai/api/v1/models?output_modalities=transcription";
const TRANSCRIPTIONS: &str = "https://openrouter.ai/api/v1/audio/transcriptions";
pub const PREFERRED: &str = "elevenlabs/scribe-v2";
const CACHE: &str = "openrouter-transcription-catalog.json";

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
  id: String,
  name: String,
}
#[derive(Deserialize)]
struct Catalog {
  data: Vec<RemoteModel>,
}
#[derive(Deserialize)]
struct RemoteModel {
  id: String,
  name: String,
  #[serde(default)]
  architecture: Architecture,
}
#[derive(Default, Deserialize)]
struct Architecture {
  #[serde(default)]
  input_modalities: Vec<String>,
  #[serde(default)]
  output_modalities: Vec<String>,
}

fn transcription_models(catalog: Catalog) -> Vec<Entry> {
  let mut seen = HashSet::new();
  let mut models: Vec<_> = catalog
    .data
    .into_iter()
    .filter(|m| {
      !m.id.trim().is_empty()
        && m.architecture.input_modalities.iter().any(|v| v == "audio")
        && m.architecture.output_modalities.iter().any(|v| v == "transcription")
        && seen.insert(m.id.clone())
    })
    .map(|m| Entry {
      name: if m.name.trim().is_empty() { m.id.clone() } else { m.name },
      id: m.id,
    })
    .collect();
  models.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
  models
}

pub struct OpenRouterSpeech {
  key: KeySource,
  models: RwLock<Vec<Entry>>,
  refreshed: tokio::sync::Mutex<Option<Instant>>,
}
impl OpenRouterSpeech {
  pub fn new(app: &AppHandle, key: KeySource) -> Self {
    let models = app
      .store(CACHE)
      .ok()
      .and_then(|s| s.get("models"))
      .and_then(|v| serde_json::from_value(v).ok())
      .unwrap_or_default();
    Self {
      key,
      models: RwLock::new(models),
      refreshed: Default::default(),
    }
  }

  pub fn has_model(&self, id: &str) -> bool {
    self.models.read().unwrap().iter().any(|m| m.id == id)
  }

  pub async fn refresh(&self, app: &AppHandle, force: bool) -> Result<(), String> {
    let mut last = self.refreshed.lock().await;
    if !force && last.is_some_and(|t| t.elapsed() < Duration::from_secs(900)) {
      return Ok(());
    }
    let client = crate::custom::client(Duration::from_secs(8)).map_err(|_| "Could not open the model catalog.")?;
    let response = client
      .get(MODELS)
      .send()
      .await
      .map_err(|_| "Could not reach OpenRouter's transcription catalog.")?;
    if !response.status().is_success() {
      return Err(format!(
        "OpenRouter model catalog returned HTTP {}.",
        response.status().as_u16()
      ));
    }
    let catalog = response
      .json::<Catalog>()
      .await
      .map_err(|_| "OpenRouter returned an unreadable transcription catalog.")?;
    let models = transcription_models(catalog);
    if let Ok(store) = app.store(CACHE) {
      store.set("models", serde_json::json!(models));
      if store.save().is_err() {
        tracing::warn!("could not cache transcription catalog");
      }
    }
    *self.models.write().unwrap() = models;
    *last = Some(Instant::now());
    Ok(())
  }
}

impl SttAdapter for OpenRouterSpeech {
  fn descriptor(&self) -> ProviderDescriptor {
    let languages = batch_languages();
    let models: Vec<_> = self
      .models
      .read()
      .unwrap()
      .iter()
      .map(|m| ModelInfo {
        id: m.id.clone(),
        name: m.name.clone(),
        languages: languages.clone(),
        keyterms: false,
      })
      .collect();
    let default_model = models
      .iter()
      .find(|m| m.id == PREFERRED)
      .or(models.first())
      .map(|m| m.id.clone())
      .unwrap_or_default();
    ProviderDescriptor {
      id: "openrouter".into(),
      name: "OpenRouter".into(),
      models,
      default_model,
      multi_key: false,
    }
  }
  fn remote_model_setting(&self) -> Option<&'static str> {
    Some("openrouter_stt_model")
  }
  fn configured(&self) -> bool {
    (self.key)().is_some()
  }
  fn resolve(&self, model: &str, language: &str, keyterms: Vec<String>) -> Result<SttOptions, ProviderError> {
    let descriptor = self.descriptor();
    if descriptor.model(model).is_none() {
      return Err(ProviderError::Protocol(
        "Choose an available OpenRouter transcription model in Speech to text settings.".into(),
      ));
    }
    descriptor.resolve(model, language, keyterms)
  }
  fn spawn(&self, ctx: StreamCtx) {
    let key = (self.key)();
    let endpoint = if key.is_none() {
      Err(ProviderError::MissingKey)
    } else if !self.has_model(&ctx.options.model) {
      Err(ProviderError::Unsupported("OpenRouter transcription model".into()))
    } else {
      Ok(url::Url::parse(TRANSCRIPTIONS).expect("static OpenRouter URL"))
    };
    spawn_batch(ctx, endpoint, key);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn catalog_excludes_chat_and_synthesis_and_deduplicates_models() {
    let row = |id: &str, input: &str, output: &str| serde_json::json!({"id":id,"name":id,"architecture":{"input_modalities":[input],"output_modalities":[output]}});
    let valid = row("test/stt", "audio", "transcription");
    let models = transcription_models(
      serde_json::from_value(serde_json::json!({"data":[
        row("test/chat","audio","text"),row("test/voice","text","audio"),row("malformed","text","transcription"),
        valid.clone(),valid,{"id":"unknown","name":"unknown"}
      ]}))
      .unwrap(),
    );
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "test/stt");
    let provider = OpenRouterSpeech {
      key: std::sync::Arc::new(|| None),
      models: RwLock::new(models),
      refreshed: Default::default(),
    };
    assert!(!provider.configured());
    assert!(provider.resolve("test/chat", "en", vec![]).is_err());
    assert_eq!(provider.resolve("test/stt", "multi", vec![]).unwrap().model, "test/stt");
  }
}

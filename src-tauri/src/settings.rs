//! App settings: one versioned struct, owned and persisted by Rust (Tauri Store
//! `prefs.json`, key `settings`). WebViews read and patch it only through commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub const SETTINGS_VERSION: u32 = 7;
const DEFAULT_LANGUAGE: &str = "en";

fn speech_provider(id: &str) -> &str {
  match id {
    "deepgram" | "elevenlabs" | "local" | "custom" | "openrouter" => id,
    _ => "deepgram",
  }
}
/// A paid model on purpose: the two free defaults before it were both withdrawn by OpenRouter.
pub const DEFAULT_OPENROUTER_MODEL: &str = "anthropic/claude-haiku-5.5";
/// Former defaults that OpenRouter no longer serves (HTTP 404).
const DEAD_OPENROUTER_MODELS: &[&str] = &["openai/gpt-oss-20b:free", "dots-studio/dots-3-note-preview:free"];

/// Every field has a default so an older or partial stored object keeps the fields it has
/// instead of resetting everything.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
  pub version: u32,
  // Delivery
  pub auto_paste: bool,
  /// Adapt prose to the local caret boundaries. No surrounding text leaves the device.
  pub smart_paste: bool,
  pub autostart: bool,
  // Speech to text
  pub stt_provider: String,
  pub deepgram_model: String,
  pub openrouter_stt_model: String,
  pub elevenlabs_model: String,
  pub custom_speech: crate::custom::Connection,
  pub custom_refinement: crate::custom::Connection,
  /// App language code (`en`, `bn`, `multi`, ...).
  pub language: String,
  /// Only inactive providers are stored here. The active provider uses `language`.
  pub other_stt_languages: BTreeMap<String, String>,
  /// Local speech model (catalog id) when `stt_provider` is `local`.
  pub local_stt_model: String,
  /// Catalog id to a folder the user pointed to ("Use a model on this PC").
  pub local_model_paths: BTreeMap<String, String>,
  /// Folder for downloaded speech models; `None` is the app's own store.
  pub local_models_dir: Option<String>,
  // Audio
  pub input_device: Option<String>,
  pub echo_cancellation: bool,
  pub noise_suppression: bool,
  /// Mute other apps' audio while dictating (calls and meetings are left alone).
  pub mute_audio: bool,
  /// Short sounds when the Flow Bar opens and closes.
  pub sound_effects: bool,
  // Appearance
  /// `light`, `dark`, or `system`.
  pub theme: String,
  // AI refinement
  pub ai_refine: bool,
  pub ai_provider: String,
  pub openrouter_model: String,
  /// Ollama model tag for local refinement (empty until the user picks one).
  pub ollama_model: String,
  /// LM Studio model key for local refinement (empty until the user picks one).
  pub lmstudio_model: String,
  // History
  /// Days to keep local recordings (0 = keep forever). Transcripts are always kept.
  pub audio_retention_days: u32,
  // Flow Bar
  /// Screen edge the Flow Bar docks to: `bottom`, `top`, `left`, or `right`.
  pub flowbar_edge: String,
  // Formatting
  /// Safe spacing, "i" to "I", and capitals after spoken sentence commands.
  pub smart_formatting: bool,
  // Privacy and context
  /// Read the text before the caret (never secure fields) to help AI refinement. Ephemeral.
  pub context_awareness: bool,
  /// `off`, `suggest`, or `auto`: learn dictionary entries from fixes made right after a paste.
  pub correction_learning: String,
  // Coding
  /// Casing commands, code symbols, and shell-friendly text in code editors and terminals.
  pub coding_awareness: bool,
  // Notetaker
  /// Speech provider for meetings. Empty follows dictation.
  pub notetaker_stt_provider: String,
  /// Speech model for meetings. Empty uses the model picked for that provider.
  pub notetaker_stt_model: String,
  /// Language for meetings. Empty uses the language picked for that provider.
  pub notetaker_language: String,
  /// Chat provider for titles, summaries and Ask. Empty follows AI refinement.
  pub notetaker_chat_provider: String,
  /// Chat model for meetings. Empty uses the model picked for that provider.
  pub notetaker_chat_model: String,
  /// Show text while the meeting is recorded.
  pub notetaker_live_transcript: bool,
  /// Transcribe the stored audio again after Stop for a cleaner transcript.
  pub notetaker_second_pass: bool,
  /// Write a summary and a title when a meeting ends.
  pub notetaker_auto_summary: bool,
  /// Keep the Notepad out of screen shares and screenshots.
  pub notetaker_hide_from_capture: bool,
  /// A recording stops by itself after this many minutes.
  pub notetaker_max_minutes: u32,
  // Window
  /// Main window size in logical pixels, restored at startup. Not user-editable.
  pub window_size: Option<[u32; 2]>,
}

/// Recording lengths offered for the Notetaker.
pub const NOTETAKER_MINUTES: std::ops::RangeInclusive<u32> = 5..=480;

/// Longest finite retention offered.
pub const MAX_RETENTION_DAYS: u32 = 3_650;

impl Default for Settings {
  fn default() -> Self {
    Self {
      version: SETTINGS_VERSION,
      auto_paste: true,
      smart_paste: true,
      autostart: false,
      stt_provider: "deepgram".into(),
      deepgram_model: crate::providers::deepgram::DEFAULT_MODEL.into(),
      openrouter_stt_model: crate::providers::openrouter::PREFERRED.into(),
      elevenlabs_model: crate::providers::elevenlabs::DEFAULT_MODEL.into(),
      custom_speech: Default::default(),
      custom_refinement: Default::default(),
      language: DEFAULT_LANGUAGE.into(),
      other_stt_languages: BTreeMap::new(),
      local_stt_model: String::new(),
      local_model_paths: BTreeMap::new(),
      local_models_dir: None,
      input_device: None,
      echo_cancellation: true,
      noise_suppression: true,
      mute_audio: true,
      sound_effects: true,
      theme: "system".into(),
      ai_refine: true,
      ai_provider: "openrouter".into(),
      openrouter_model: DEFAULT_OPENROUTER_MODEL.into(),
      ollama_model: String::new(),
      lmstudio_model: String::new(),
      audio_retention_days: 14,
      flowbar_edge: "bottom".into(),
      smart_formatting: true,
      context_awareness: false,
      correction_learning: "suggest".into(),
      coding_awareness: true,
      notetaker_stt_provider: String::new(),
      notetaker_stt_model: String::new(),
      notetaker_language: String::new(),
      notetaker_chat_provider: String::new(),
      notetaker_chat_model: String::new(),
      notetaker_live_transcript: true,
      notetaker_second_pass: true,
      notetaker_auto_summary: true,
      notetaker_hide_from_capture: true,
      notetaker_max_minutes: 180,
      window_size: None,
    }
  }
}

impl Settings {
  /// Parses a stored value. Missing fields keep defaults; a mistyped object yields defaults.
  pub fn from_stored(value: serde_json::Value) -> Self {
    let saved_speech = value.get("stt_provider").and_then(|id| id.as_str()).map(str::to_owned);
    // In v5 the inactive slot belonged to OpenRouter only when another provider was active.
    let legacy_router_language = value
      .get("inactive_stt_language")
      .and_then(|v| v.as_str())
      .filter(|_| saved_speech.as_deref() != Some("openrouter"))
      .map(str::to_owned);
    let saved_provider = value
      .get("ai_provider")
      .map(|id| id.as_str().unwrap_or_default().to_owned());
    let saved_enabled = value.get("ai_refine").and_then(|v| v.as_bool());
    let mut s: Settings = serde_json::from_value(value).unwrap_or_else(|_| {
      let mut defaults = Self::default();
      if let Some(id) = saved_speech {
        defaults.stt_provider = id;
      }
      if let Some(id) = saved_provider {
        defaults.ai_provider = id;
      }
      if let Some(enabled) = saved_enabled {
        defaults.ai_refine = enabled;
      }
      defaults
    });
    if let Some(language) = legacy_router_language {
      s.other_stt_languages.entry("openrouter".into()).or_insert(language);
    }
    s.sanitize();
    s
  }

  fn sanitize(&mut self) {
    if crate::refine::provider(&self.ai_provider).is_none() {
      // An upgrade must not send dictation to another service without an explicit opt-in.
      self.ai_refine = false;
      self.ai_provider = "openrouter".into();
    }
    self.ollama_model = self.ollama_model.trim().to_string();
    self.lmstudio_model = self.lmstudio_model.trim().to_string();
    if speech_provider(&self.stt_provider) != self.stt_provider {
      self.stt_provider = "deepgram".into();
    }
    if crate::local_asr::catalog::get(&self.local_stt_model).is_none() {
      self.local_stt_model.clear();
    }
    self
      .local_model_paths
      .retain(|id, path| crate::local_asr::catalog::get(id).is_some() && !path.trim().is_empty());
    self.local_models_dir = self
      .local_models_dir
      .take()
      .map(|d| d.trim().to_string())
      .filter(|d| !d.is_empty());
    if self.openrouter_model.trim().is_empty() || DEAD_OPENROUTER_MODELS.contains(&self.openrouter_model.as_str()) {
      self.openrouter_model = DEFAULT_OPENROUTER_MODEL.into();
    }
    if self.openrouter_stt_model.trim().is_empty() {
      self.openrouter_stt_model = crate::providers::openrouter::PREFERRED.into();
    }
    if self.deepgram_model.trim().is_empty() {
      self.deepgram_model = crate::providers::deepgram::DEFAULT_MODEL.into();
    }
    if self.elevenlabs_model.trim().is_empty() {
      self.elevenlabs_model = crate::providers::elevenlabs::DEFAULT_MODEL.into();
    }
    if self.language.trim().is_empty() {
      self.language = DEFAULT_LANGUAGE.into();
    }
    self
      .other_stt_languages
      .retain(|id, language| id != &self.stt_provider && speech_provider(id) == id && !language.trim().is_empty());
    if self.input_device.as_deref().is_some_and(|d| d.is_empty()) {
      self.input_device = None;
    }
    self.audio_retention_days = self.audio_retention_days.min(MAX_RETENTION_DAYS);
    self.window_size = self
      .window_size
      .map(|[w, h]| [w.clamp(960, 7_680), h.clamp(620, 4_320)]);
    if crate::learning::Mode::parse(&self.correction_learning).is_none() {
      self.correction_learning = "suggest".into();
    }
    if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
      self.theme = "system".into();
    }
    if crate::flowbar::Edge::parse(&self.flowbar_edge).is_none() {
      self.flowbar_edge = "bottom".into();
    }
    if !self.notetaker_stt_provider.is_empty()
      && speech_provider(&self.notetaker_stt_provider) != self.notetaker_stt_provider
    {
      self.notetaker_stt_provider.clear();
    }
    if !self.notetaker_chat_provider.is_empty() && crate::refine::provider(&self.notetaker_chat_provider).is_none() {
      self.notetaker_chat_provider.clear();
    }
    // A model or language override belongs to the provider picked with it.
    if self.notetaker_stt_provider.is_empty() {
      self.notetaker_stt_model.clear();
      self.notetaker_language.clear();
    }
    if self.notetaker_chat_provider.is_empty() {
      self.notetaker_chat_model.clear();
    }
    for value in [
      &mut self.notetaker_stt_model,
      &mut self.notetaker_language,
      &mut self.notetaker_chat_model,
    ] {
      *value = value.trim().to_string();
    }
    self.notetaker_max_minutes = self
      .notetaker_max_minutes
      .clamp(*NOTETAKER_MINUTES.start(), *NOTETAKER_MINUTES.end());
    self.version = SETTINGS_VERSION;
  }

  /// The model picked for a speech provider.
  pub fn speech_model(&self, provider: &str) -> &str {
    match provider {
      "elevenlabs" => &self.elevenlabs_model,
      "custom" => &self.custom_speech.model,
      "openrouter" => &self.openrouter_stt_model,
      "local" => &self.local_stt_model,
      _ => &self.deepgram_model,
    }
  }

  /// The language picked for a speech provider (each provider remembers its own).
  pub fn speech_language(&self, provider: &str) -> &str {
    if provider == self.stt_provider {
      &self.language
    } else {
      self
        .other_stt_languages
        .get(provider)
        .map(String::as_str)
        .unwrap_or(DEFAULT_LANGUAGE)
    }
  }

  pub fn stt_model(&self) -> &str {
    self.speech_model(&self.stt_provider)
  }

  /// The model picked for a chat provider.
  pub fn chat_model(&self, provider: &str) -> &str {
    match provider {
      "ollama" => &self.ollama_model,
      "custom" => &self.custom_refinement.model,
      "lmstudio" => &self.lmstudio_model,
      _ => &self.openrouter_model,
    }
  }

  /// Model id for the selected refinement provider.
  pub fn refine_model(&self) -> &str {
    self.chat_model(&self.ai_provider)
  }

  /// Speech provider, model and language for meetings: `(provider, model, language)`.
  pub fn notetaker_stt(&self) -> (&str, &str, &str) {
    if self.notetaker_stt_provider.is_empty() {
      return (&self.stt_provider, self.stt_model(), &self.language);
    }
    let provider = self.notetaker_stt_provider.as_str();
    let model = match self.notetaker_stt_model.as_str() {
      "" => self.speech_model(provider),
      // A custom server has one model: the one saved with its URL.
      _ if provider == "custom" => self.speech_model(provider),
      model => model,
    };
    let language = match self.notetaker_language.as_str() {
      "" => self.speech_language(provider),
      language => language,
    };
    (provider, model, language)
  }

  /// Chat provider and model for meeting titles, summaries and Ask: `(provider, model)`.
  pub fn notetaker_chat(&self) -> (&str, &str) {
    if self.notetaker_chat_provider.is_empty() {
      return (&self.ai_provider, self.refine_model());
    }
    let provider = self.notetaker_chat_provider.as_str();
    let model = match self.notetaker_chat_model.as_str() {
      "" => self.chat_model(provider),
      model => model,
    };
    (provider, model)
  }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct SettingsPatch {
  #[serde(skip)]
  pub custom_speech: Option<crate::custom::Connection>,
  #[serde(skip)]
  pub custom_refinement: Option<crate::custom::Connection>,
  pub auto_paste: Option<bool>,
  pub smart_paste: Option<bool>,
  pub stt_provider: Option<String>,
  pub deepgram_model: Option<String>,
  pub openrouter_stt_model: Option<String>,
  pub elevenlabs_model: Option<String>,
  pub language: Option<String>,
  pub local_stt_model: Option<String>,
  pub local_model_paths: Option<BTreeMap<String, String>>,
  /// Empty string selects the app's own model store.
  pub local_models_dir: Option<String>,
  /// Empty string selects the system default microphone.
  pub input_device: Option<String>,
  pub echo_cancellation: Option<bool>,
  pub noise_suppression: Option<bool>,
  pub mute_audio: Option<bool>,
  pub sound_effects: Option<bool>,
  pub theme: Option<String>,
  pub ai_refine: Option<bool>,
  pub ai_provider: Option<String>,
  pub openrouter_model: Option<String>,
  pub ollama_model: Option<String>,
  pub lmstudio_model: Option<String>,
  pub audio_retention_days: Option<u32>,
  pub flowbar_edge: Option<String>,
  pub smart_formatting: Option<bool>,
  pub context_awareness: Option<bool>,
  pub correction_learning: Option<String>,
  pub coding_awareness: Option<bool>,
  /// Empty string follows dictation.
  pub notetaker_stt_provider: Option<String>,
  pub notetaker_stt_model: Option<String>,
  pub notetaker_language: Option<String>,
  /// Empty string follows AI refinement.
  pub notetaker_chat_provider: Option<String>,
  pub notetaker_chat_model: Option<String>,
  pub notetaker_live_transcript: Option<bool>,
  pub notetaker_second_pass: Option<bool>,
  pub notetaker_auto_summary: Option<bool>,
  pub notetaker_hide_from_capture: Option<bool>,
  pub notetaker_max_minutes: Option<u32>,
}

impl SettingsPatch {
  /// Names of the fields this patch sets (for diagnostics; no values).
  pub fn fields(&self) -> Vec<&'static str> {
    let mut f = Vec::new();
    macro_rules! has {
      ($($n:ident),*) => { $( if self.$n.is_some() { f.push(stringify!($n)); } )* };
    }
    has!(
      custom_speech,
      custom_refinement,
      auto_paste,
      smart_paste,
      stt_provider,
      deepgram_model,
      openrouter_stt_model,
      elevenlabs_model,
      language,
      local_stt_model,
      local_model_paths,
      local_models_dir,
      input_device,
      echo_cancellation,
      noise_suppression,
      mute_audio,
      sound_effects,
      theme,
      ai_refine,
      ai_provider,
      openrouter_model,
      ollama_model,
      lmstudio_model,
      audio_retention_days,
      flowbar_edge,
      smart_formatting,
      context_awareness,
      correction_learning,
      coding_awareness,
      notetaker_stt_provider,
      notetaker_stt_model,
      notetaker_language,
      notetaker_chat_provider,
      notetaker_chat_model,
      notetaker_live_transcript,
      notetaker_second_pass,
      notetaker_auto_summary,
      notetaker_hide_from_capture,
      notetaker_max_minutes
    );
    f
  }

  pub fn apply(self, s: &mut Settings) {
    macro_rules! set {
      ($($f:ident),*) => { $( if let Some(v) = self.$f { s.$f = v; } )* };
    }
    set!(
      custom_speech,
      custom_refinement,
      auto_paste,
      smart_paste,
      echo_cancellation,
      noise_suppression,
      mute_audio,
      sound_effects,
      ai_refine,
      audio_retention_days,
      smart_formatting,
      context_awareness,
      coding_awareness,
      notetaker_live_transcript,
      notetaker_second_pass,
      notetaker_auto_summary,
      notetaker_hide_from_capture,
      notetaker_max_minutes
    );
    // Picking another provider for meetings drops the model and language picked for the old one,
    // unless the same patch sets them.
    if let Some(v) = self.notetaker_stt_provider {
      let provider = v.to_lowercase();
      if provider != s.notetaker_stt_provider {
        s.notetaker_stt_model.clear();
        s.notetaker_language.clear();
      }
      s.notetaker_stt_provider = provider;
    }
    if let Some(v) = self.notetaker_chat_provider {
      let provider = v.to_lowercase();
      if provider != s.notetaker_chat_provider {
        s.notetaker_chat_model.clear();
      }
      s.notetaker_chat_provider = provider;
    }
    set!(notetaker_stt_model, notetaker_language, notetaker_chat_model);
    if let Some(v) = self.stt_provider {
      let provider = v.to_lowercase();
      let provider = speech_provider(&provider);
      if provider != s.stt_provider {
        let next = s
          .other_stt_languages
          .remove(provider)
          .unwrap_or_else(|| DEFAULT_LANGUAGE.into());
        let previous = std::mem::replace(&mut s.language, next);
        s.other_stt_languages.insert(s.stt_provider.clone(), previous);
        s.stt_provider = provider.into();
      }
    }
    if let Some(v) = self.ai_provider {
      s.ai_provider = v.to_lowercase();
    }
    set!(
      deepgram_model,
      openrouter_stt_model,
      elevenlabs_model,
      language,
      local_stt_model,
      openrouter_model,
      ollama_model,
      lmstudio_model,
      flowbar_edge,
      correction_learning,
      theme
    );
    if let Some(v) = self.input_device {
      s.input_device = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = self.local_model_paths {
      s.local_model_paths = v;
    }
    if let Some(v) = self.local_models_dir {
      s.local_models_dir = Some(v);
    }
    s.sanitize();
  }
}

/// Builds settings from older versioned objects or v1's loose keys.
pub fn migrate(get: impl Fn(&str) -> Option<serde_json::Value>) -> (Settings, bool) {
  if let Some(v) = get("settings") {
    let migrate = v["version"].as_u64().unwrap_or(0) < u64::from(SETTINGS_VERSION);
    return (Settings::from_stored(v), migrate);
  }
  let mut s = get("behavior").map(Settings::from_stored).unwrap_or_default();
  let text = |k: &str| {
    get(k)
      .and_then(|v| v.as_str().map(str::to_string))
      .filter(|v| !v.is_empty())
  };
  if let Some(m) = text("model") {
    s.openrouter_model = m;
  }
  if let Some(l) = text("language") {
    s.language = l;
  }
  s.sanitize();
  (s, true)
}

pub fn load(app: &AppHandle) -> Settings {
  let Ok(store) = app.store("prefs.json") else {
    return Settings::default();
  };
  let (settings, migrated) = migrate(|k| store.get(k));
  if migrated {
    store.set("settings", serde_json::to_value(&settings).unwrap_or_default());
    for k in ["behavior", "model", "megallm_model", "megallm_key", "language"] {
      store.delete(k);
    }
    let _ = store.save();
    tracing::info!("settings migrated to v{SETTINGS_VERSION}");
  }
  settings
}

pub fn save(app: &AppHandle, settings: &Settings) -> Result<(), String> {
  let store = app.store("prefs.json").map_err(|e| e.to_string())?;
  let previous = store.get("settings");
  store.set("settings", serde_json::to_value(settings).map_err(|e| e.to_string())?);
  if let Err(error) = store.save() {
    if let Some(previous) = previous {
      store.set("settings", previous);
    } else {
      store.delete("settings");
    }
    return Err(error.to_string());
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashMap;

  fn select_speech(s: &mut Settings, provider: &str) {
    SettingsPatch {
      stt_provider: Some(provider.into()),
      ..Default::default()
    }
    .apply(s);
  }

  #[test]
  fn speech_providers_restore_their_own_model_and_language_after_reload() {
    let mut s = Settings::default();
    let choices = [
      ("deepgram", "nova-3", "nova-2", "de"),
      ("openrouter", "elevenlabs/scribe-v2", "openai/whisper-1", "multi"),
      ("elevenlabs", "scribe_v2_realtime", "scribe_v2_realtime", "bn"),
      ("local", "", "whisper-turbo", "fr"),
      ("custom", "", "my/transcriber", "es"),
    ];
    for (id, initial, selected, language) in choices {
      select_speech(&mut s, id);
      assert_eq!((s.stt_model(), s.language.as_str()), (initial, "en"), "{id}");
      let mut patch = SettingsPatch {
        language: Some(language.into()),
        ..Default::default()
      };
      match id {
        "deepgram" => patch.deepgram_model = Some(selected.into()),
        "openrouter" => patch.openrouter_stt_model = Some(selected.into()),
        "local" => patch.local_stt_model = Some(selected.into()),
        "custom" => {
          patch.custom_speech = Some(crate::custom::Connection {
            base_url: "http://localhost:8822/v1".into(),
            model: selected.into(),
          })
        }
        _ => (),
      }
      patch.apply(&mut s);
    }
    for (id, _, selected, language) in choices.into_iter().rev() {
      s = Settings::from_stored(serde_json::to_value(s).unwrap());
      select_speech(&mut s, id);
      assert_eq!((s.stt_model(), s.language.as_str()), (selected, language), "{id}");
    }
    SettingsPatch {
      stt_provider: Some("openrouter".into()),
      language: Some("bn".into()),
      ..Default::default()
    }
    .apply(&mut s);
    select_speech(&mut s, "openrouter");
    assert_eq!(s.language, "bn");
    select_speech(&mut s, "deepgram");
    assert_eq!(s.language, "de");
  }

  #[test]
  fn upgrading_keeps_saved_models_and_attributes_the_old_language_to_the_active_provider() {
    for model in ["openai/whisper-large-v3-turbo", "openai/whisper-1", "unlisted/saved"] {
      let legacy = serde_json::json!({"version":4, "stt_provider":"openrouter","openrouter_stt_model":model,
        "language":"bn","openrouter_model":"chat/choice","local_stt_model":"parakeet-v3",
        "custom_speech":{"base_url":"http://localhost:8822/v1","model":"whisper-1"}});
      let (mut s, changed) = migrate(|key| (key == "settings").then(|| legacy.clone()));
      assert!(changed);
      assert_eq!(
        (s.stt_model(), s.language.as_str(), s.refine_model()),
        (model, "bn", "chat/choice")
      );
      for (provider, saved_model) in [
        ("local", "parakeet-v3"),
        ("custom", "whisper-1"),
        ("deepgram", "nova-3"),
      ] {
        select_speech(&mut s, provider);
        assert_eq!((s.stt_model(), s.language.as_str()), (saved_model, "en"));
      }
      select_speech(&mut s, "openrouter");
      assert_eq!((s.stt_model(), s.language.as_str()), (model, "bn"));
      let persisted = serde_json::to_value(&s).unwrap();
      let (again, changed) = migrate(|key| (key == "settings").then(|| persisted.clone()));
      assert!(!changed);
      assert_eq!(again, s);
    }
    let mut s =
      Settings::from_stored(serde_json::json!({"version":5, "language":"bn","inactive_stt_language":"multi"}));
    select_speech(&mut s, "openrouter");
    assert_eq!(s.language, "multi");
    select_speech(&mut s, "deepgram");
    assert_eq!(s.language, "bn");
  }

  #[test]
  fn openrouter_speech_and_refinement_selections_are_independent() {
    let mut settings =
      Settings::from_stored(serde_json::json!({"ai_provider":"openrouter","openrouter_model":"chat/choice"}));
    assert_eq!(settings.stt_provider, "deepgram");
    SettingsPatch {
      stt_provider: Some("OpenRouter".into()),
      openrouter_stt_model: Some("speech/choice".into()),
      ..Default::default()
    }
    .apply(&mut settings);
    let saved = Settings::from_stored(serde_json::to_value(&settings).unwrap());
    assert_eq!(saved.stt_provider, "openrouter");
    assert_eq!(saved.stt_model(), "speech/choice");
    assert_eq!(saved.refine_model(), "chat/choice");
  }

  fn store(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
  }

  #[test]
  fn partial_settings_keep_defaults_for_missing_fields() {
    let s = Settings::from_stored(serde_json::json!({ "ai_refine": false, "auto_paste": false }));
    assert!(!s.ai_refine);
    assert!(!s.auto_paste);
    assert!(s.echo_cancellation);
    assert_eq!(s.stt_provider, "deepgram");
    assert_eq!(s.deepgram_model, "nova-3");
  }

  #[test]
  fn v1_store_migrates_including_loose_keys() {
    let m = store(&[
      (
        "behavior",
        serde_json::json!({
          "auto_paste": true, "silence_secs": 2, "stream_insert": false, "autostart": true,
          "ai_refine": true, "ai_provider": "megallm", "stt_provider": "elevenlabs",
          "echo_cancellation": false, "noise_suppression": true
        }),
      ),
      ("model", serde_json::json!("openai/gpt-oss-20b:free")),
      ("megallm_model", serde_json::json!("claude-x")),
      ("language", serde_json::json!("en-US")),
    ]);
    let (s, migrated) = migrate(|k| m.get(k).cloned());
    assert!(migrated);
    assert_eq!(s.ai_provider, "openrouter");
    assert!(!s.ai_refine);
    assert_eq!(s.stt_provider, "elevenlabs");
    assert!(!s.echo_cancellation);
    assert!(serde_json::to_value(&s).unwrap().get("megallm_model").is_none());
    assert_eq!(s.language, "en-US");
    assert_eq!(s.openrouter_model, DEFAULT_OPENROUTER_MODEL, "dead model replaced");
    assert_eq!(s.version, SETTINGS_VERSION);
  }

  #[test]
  fn current_settings_are_not_remigrated() {
    let m = store(&[
      (
        "settings",
        serde_json::json!({ "version": SETTINGS_VERSION, "language": "bn" }),
      ),
      ("language", serde_json::json!("fr")),
    ]);
    let (s, migrated) = migrate(|k| m.get(k).cloned());
    assert!(!migrated);
    assert_eq!(s.language, "bn");
  }

  #[test]
  fn a_withdrawn_default_model_is_replaced_and_a_chosen_model_is_kept() {
    for dead in DEAD_OPENROUTER_MODELS {
      let m = store(&[(
        "settings",
        serde_json::json!({ "version": SETTINGS_VERSION, "openrouter_model": dead }),
      )]);
      let (s, _) = migrate(|k| m.get(k).cloned());
      assert_eq!(s.openrouter_model, DEFAULT_OPENROUTER_MODEL, "{dead}");
      assert_eq!(s.notetaker_chat(), ("openrouter", DEFAULT_OPENROUTER_MODEL));
    }
    assert!(!DEAD_OPENROUTER_MODELS.contains(&DEFAULT_OPENROUTER_MODEL));
    let m = store(&[(
      "settings",
      serde_json::json!({ "version": SETTINGS_VERSION, "openrouter_model": "google/gemini-2.5-flash-lite" }),
    )]);
    assert_eq!(
      migrate(|k| m.get(k).cloned()).0.openrouter_model,
      "google/gemini-2.5-flash-lite"
    );
  }

  #[test]
  fn removed_provider_migrates_once_without_enabling_a_different_service() {
    for (previous, enabled) in [
      ("megallm", false),
      ("openrouter", true),
      ("lmstudio", true),
      ("ollama", true),
    ] {
      let old = serde_json::json!({ "version":3, "ai_provider":previous, "ai_refine":true,
        "openrouter_model":"keep-this", "megallm_model":"retired", "language":"bn" });
      let (s, changed) = migrate(|key| (key == "settings").then(|| old.clone()));
      assert!(changed);
      assert_eq!(s.ai_refine, enabled);
      assert_eq!(s.ai_provider, if enabled { previous } else { "openrouter" });
      assert_eq!(s.openrouter_model, "keep-this");
      assert_eq!(s.language, "bn");
      let saved = serde_json::to_value(&s).unwrap();
      assert!(saved.get("megallm_model").is_none());
      assert!(!migrate(|key| (key == "settings").then(|| saved.clone())).1);
    }
  }

  #[test]
  fn invalid_values_fall_back_safely() {
    assert_eq!(
      Settings::from_stored(serde_json::json!({ "ai_refine": "yes" })),
      Settings::default()
    );
    assert_eq!(
      Settings::from_stored(serde_json::json!({ "stt_provider": "whisper" })).stt_provider,
      "deepgram"
    );
    assert_eq!(Settings::from_stored(serde_json::json!("garbage")), Settings::default());
    for (id, enabled) in [("megallm", true), ("ollama", false)] {
      let s = Settings::from_stored(serde_json::json!({
        "ai_provider": id, "ai_refine": enabled, "audio_retention_days": "invalid"
      }));
      assert!(!s.ai_refine);
      assert_eq!(s.ai_provider, if id == "ollama" { "ollama" } else { "openrouter" });
    }
  }

  #[test]
  fn patch_validates_and_clears_device() {
    let mut s = Settings {
      input_device: Some("wasapi:x".into()),
      ..Default::default()
    };
    SettingsPatch {
      stt_provider: Some("ElevenLabs".into()),
      ai_provider: Some("bogus".into()),
      input_device: Some(String::new()),
      language: Some("bn".into()),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.stt_provider, "elevenlabs");
    assert_eq!(s.ai_provider, "openrouter");
    assert_eq!(s.input_device, None);
    assert_eq!(s.language, "bn");
    assert_eq!(s.stt_model(), "scribe_v2_realtime");
  }

  #[test]
  fn retention_defaults_to_14_days_and_is_bounded() {
    assert_eq!(Settings::default().audio_retention_days, 14);
    let s = Settings::from_stored(serde_json::json!({ "audio_retention_days": 999_999 }));
    assert_eq!(s.audio_retention_days, MAX_RETENTION_DAYS);
    let mut s = Settings::default();
    SettingsPatch {
      audio_retention_days: Some(0),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.audio_retention_days, 0, "0 keeps recordings forever");
  }

  #[test]
  fn window_size_is_clamped() {
    let s = Settings::from_stored(serde_json::json!({ "window_size": [100, 99_999] }));
    assert_eq!(s.window_size, Some([960, 4_320]));
    assert_eq!(Settings::default().window_size, None);
  }

  #[test]
  fn privacy_defaults() {
    let s = Settings::default();
    assert!(!s.context_awareness, "context is opt-in");
    assert_eq!(s.correction_learning, "suggest");
    assert_eq!(
      Settings::from_stored(serde_json::json!({ "correction_learning": "always" })).correction_learning,
      "suggest"
    );
  }

  #[test]
  fn flowbar_edge_is_validated() {
    assert_eq!(Settings::default().flowbar_edge, "bottom");
    assert_eq!(
      Settings::from_stored(serde_json::json!({ "flowbar_edge": "left" })).flowbar_edge,
      "left"
    );
    assert_eq!(
      Settings::from_stored(serde_json::json!({ "flowbar_edge": "middle" })).flowbar_edge,
      "bottom"
    );
  }

  #[test]
  fn local_refine_providers_are_accepted() {
    let s = Settings::from_stored(serde_json::json!({ "ai_provider": "ollama", "ollama_model": " gemma3:4b " }));
    assert_eq!(s.ai_provider, "ollama");
    assert_eq!(s.refine_model(), "gemma3:4b");
    let s =
      Settings::from_stored(serde_json::json!({ "ai_provider": "lmstudio", "lmstudio_model": "google/gemma-3-4b" }));
    assert_eq!(s.refine_model(), "google/gemma-3-4b");
    let s = Settings::from_stored(serde_json::json!({ "ai_provider": "nope" }));
    assert_eq!(s.ai_provider, "openrouter");
  }

  #[test]
  fn patch_sets_local_models() {
    let mut s = Settings::default();
    let patch = SettingsPatch {
      ai_provider: Some("LMStudio".into()),
      lmstudio_model: Some("qwen/qwen3-4b-2507".into()),
      ollama_model: Some("gemma3:4b".into()),
      ..Default::default()
    };
    assert!(patch.fields().contains(&"lmstudio_model"));
    patch.apply(&mut s);
    assert_eq!(s.ai_provider, "lmstudio");
    assert_eq!(s.lmstudio_model, "qwen/qwen3-4b-2507");
    assert_eq!(s.ollama_model, "gemma3:4b");
    assert_eq!(s.version, SETTINGS_VERSION);
  }

  #[test]
  fn notetaker_follows_dictation_and_refinement_until_it_gets_its_own_models() {
    let mut s = Settings::from_stored(serde_json::json!({
      "stt_provider": "elevenlabs", "language": "bn",
      "ai_provider": "ollama", "ollama_model": "gemma3:4b",
      "other_stt_languages": { "deepgram": "de" }
    }));
    assert_eq!(s.notetaker_stt(), ("elevenlabs", "scribe_v2_realtime", "bn"));
    assert_eq!(s.notetaker_chat(), ("ollama", "gemma3:4b"));
    assert!(s.notetaker_live_transcript && s.notetaker_second_pass && s.notetaker_auto_summary);
    assert!(s.notetaker_hide_from_capture);
    assert_eq!(s.notetaker_max_minutes, 180);

    // Its own provider starts from what that provider already uses for dictation.
    SettingsPatch {
      notetaker_stt_provider: Some("Deepgram".into()),
      notetaker_chat_provider: Some("openrouter".into()),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.notetaker_stt(), ("deepgram", "nova-3", "de"));
    assert_eq!(s.notetaker_chat(), ("openrouter", DEFAULT_OPENROUTER_MODEL));
    SettingsPatch {
      notetaker_stt_model: Some(" nova-2 ".into()),
      notetaker_language: Some("multi".into()),
      notetaker_chat_model: Some("google/gemini-flash".into()),
      notetaker_max_minutes: Some(9_999),
      notetaker_second_pass: Some(false),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.notetaker_stt(), ("deepgram", "nova-2", "multi"));
    assert_eq!(s.notetaker_chat(), ("openrouter", "google/gemini-flash"));
    assert_eq!(s.notetaker_max_minutes, 480);
    assert!(!s.notetaker_second_pass);
    // Dictation is untouched.
    assert_eq!(
      (s.stt_provider.as_str(), s.stt_model(), s.language.as_str()),
      ("elevenlabs", "scribe_v2_realtime", "bn")
    );
    assert_eq!(s.refine_model(), "gemma3:4b");
    let saved = Settings::from_stored(serde_json::to_value(&s).unwrap());
    assert_eq!(saved, s, "survives a reload");

    // Another provider drops the old provider's model and language; empty follows dictation again.
    SettingsPatch {
      notetaker_stt_provider: Some("local".into()),
      notetaker_chat_provider: Some("lmstudio".into()),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.notetaker_stt(), ("local", "", "en"));
    assert_eq!(s.notetaker_chat(), ("lmstudio", ""));
    SettingsPatch {
      notetaker_stt_provider: Some(String::new()),
      notetaker_chat_provider: Some(String::new()),
      notetaker_stt_model: Some("left-over".into()),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.notetaker_stt(), ("elevenlabs", "scribe_v2_realtime", "bn"));
    assert_eq!(s.notetaker_chat(), ("ollama", "gemma3:4b"));
    assert!(s.notetaker_stt_model.is_empty());

    let s = Settings::from_stored(serde_json::json!({
      "notetaker_stt_provider": "whisperx", "notetaker_chat_provider": "megallm", "notetaker_max_minutes": 0
    }));
    assert_eq!(s.notetaker_stt().0, "deepgram");
    assert_eq!(s.notetaker_chat().0, "openrouter");
    assert_eq!(s.notetaker_max_minutes, 5);
    // A custom speech server has a single model, saved with its URL.
    let s = Settings::from_stored(serde_json::json!({
      "notetaker_stt_provider": "custom", "notetaker_stt_model": "other",
      "custom_speech": { "base_url": "http://localhost:8822/v1", "model": "whisper-1" }
    }));
    assert_eq!(s.notetaker_stt(), ("custom", "whisper-1", "en"));
  }

  #[test]
  fn local_speech_settings() {
    let s = Settings::from_stored(serde_json::json!({
      "stt_provider": "local", "local_stt_model": "whisper-turbo",
      "local_model_paths": { "whisper-tiny": "D:\\models\\sv", "bogus": "x", "parakeet-v2": "" }
    }));
    assert_eq!(s.stt_provider, "local");
    assert_eq!(s.stt_model(), "whisper-turbo");
    assert_eq!(s.local_model_paths.len(), 1);
    assert_eq!(s.local_model_paths["whisper-tiny"], "D:\\models\\sv");
    let s = Settings::from_stored(serde_json::json!({ "local_stt_model": "gone" }));
    assert!(s.local_stt_model.is_empty());
    assert_eq!(s.local_models_dir, None);
    let mut s = Settings::from_stored(serde_json::json!({ "local_models_dir": r" D:\Models " }));
    assert_eq!(s.local_models_dir.as_deref(), Some(r"D:\Models"));
    SettingsPatch {
      local_models_dir: Some(String::new()),
      ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.local_models_dir, None, "empty selects the default store");
  }
}

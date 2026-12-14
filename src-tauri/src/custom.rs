//! User-selected OpenAI-compatible endpoints. Credentials belong to one operation and URL.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{credentials::SecretStore, settings::Settings};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
  Speech,
  Refinement,
}

impl Operation {
  fn route(self) -> &'static str {
    match self {
      Self::Speech => "audio/transcriptions",
      Self::Refinement => "chat/completions",
    }
  }

  pub fn config(self, settings: &Settings) -> &Connection {
    match self {
      Self::Speech => &settings.custom_speech,
      Self::Refinement => &settings.custom_refinement,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
  pub base_url: String,
  pub model: String,
}

impl Connection {
  pub fn endpoint(&self, operation: Operation) -> Result<Url, &'static str> {
    if self.model.trim().is_empty() {
      return Err("Enter the model ID used by your server.");
    }
    let raw = self.base_url.trim();
    let mut url = Url::parse(raw).map_err(|_| "Enter a complete HTTP or HTTPS URL.")?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
      return Err("Enter a complete HTTP or HTTPS URL.");
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
      return Err("Use a URL without credentials, a query string, or a fragment.");
    }
    let path = url.path().trim_end_matches('/');
    let route = operation.route();
    let path = if path.ends_with(&format!("/{route}")) {
      path.to_owned()
    } else if path.ends_with("/audio/transcriptions") || path.ends_with("/chat/completions") {
      return Err("This URL is for the other operation. Enter the API base URL.");
    } else {
      format!("{}/{route}", if path.is_empty() { "/v1" } else { path })
    };
    url.set_path(&path);
    Ok(url)
  }

  pub fn secret_name(&self, op: Operation) -> Result<String, &'static str> {
    let url = self.endpoint(op)?;
    // The URL includes the operation's concrete route. Hash it to keep credential names short.
    Ok(format!("custom.{:x}", Sha256::digest(url.as_str())))
  }

  pub fn key(&self, op: Operation, secrets: &dyn SecretStore) -> Result<Option<String>, String> {
    secrets.read(&self.secret_name(op)?).map_err(|e| e.to_string())
  }

  /// Save the write-only key with its connection. If persistence fails, restore the previous key.
  /// An absent key keeps the destination's existing credential. An empty key explicitly removes it.
  pub fn save<T>(
    self,
    op: Operation,
    key: Option<&str>,
    secrets: &dyn SecretStore,
    persist: impl FnOnce(Self) -> Result<T, String>,
  ) -> Result<T, String> {
    let name = self.secret_name(op)?;
    // Serialize the credential update and rollback with other custom connection saves.
    static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(input) = key else { return persist(self) };
    let previous = secrets.read_for_edit(&name).map_err(|e| e.to_string())?;
    let input = input.trim();
    let next = (!input.is_empty()).then_some(input);
    if next == previous.as_deref() {
      return persist(self);
    }
    let write = |value: Option<&str>| match value {
      Some(value) => secrets.set(&name, value),
      None => secrets.delete(&name),
    };
    write(next).map_err(|e| e.to_string())?;
    let result = persist(self);
    if result.is_err() {
      write(previous.as_deref()).map_err(|e| e.to_string())?;
    }
    result
  }
}

pub fn client(timeout: std::time::Duration) -> Result<reqwest::Client, reqwest::Error> {
  reqwest::Client::builder()
    .timeout(timeout)
    .redirect(reqwest::redirect::Policy::none())
    .build()
}

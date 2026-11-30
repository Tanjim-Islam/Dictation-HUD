//! Batch transcription through an OpenAI-compatible audio endpoint. Spool WAV to an
//! automatically removed temporary file, so memory use does not grow with recording length.
use std::io::{BufWriter, Seek};
use std::{sync::Arc, time::Duration};

use reqwest::multipart::{Form, Part};

use super::{
  languages, AudioMsg, ModelInfo, ProviderDescriptor, ProviderError, StreamCtx, SttAdapter, SttEvent, SAMPLE_RATE,
};
use crate::{
  credentials::SecretStore,
  custom::{self, Connection, Operation},
};

pub struct CustomSpeech {
  pub config: Connection,
  pub secrets: Arc<dyn SecretStore>,
}

impl SttAdapter for CustomSpeech {
  fn descriptor(&self) -> ProviderDescriptor {
    let model = &self.config.model;
    ProviderDescriptor {
      id: "custom".into(),
      name: "Custom".into(),
      default_model: model.clone(),
      multi_key: false,
      models: if model.is_empty() {
        Vec::new()
      } else {
        vec![ModelInfo {
          id: model.clone(),
          name: model.clone(),
          languages: batch_languages(),
          keyterms: false,
        }]
      },
    }
  }

  fn configured(&self) -> bool {
    self.config.endpoint(Operation::Speech).is_ok()
  }

  fn spawn(&self, ctx: StreamCtx) {
    let config = self.config.clone();
    let secrets = self.secrets.clone();
    let url = config
      .endpoint(Operation::Speech)
      .map_err(|e| ProviderError::Protocol(e.into()));
    let url = if ctx.options.model == config.model {
      url
    } else {
      Err(ProviderError::Protocol(
        "The speech model changed. Start the recording again.".into(),
      ))
    };
    spawn_batch(ctx, url, move || {
      config
        .key(Operation::Speech, secrets.as_ref())
        .map_err(ProviderError::Protocol)
    });
  }
}

pub(super) fn batch_languages() -> Vec<String> {
  let mut codes: Vec<_> = languages::ELEVENLABS_SCRIBE_V2
    .iter()
    .map(|(code, _)| *code)
    .chain(languages::DEEPGRAM_NOVA3.iter().copied())
    .collect();
  codes.sort_unstable();
  codes.dedup();
  codes.into_iter().map(String::from).collect()
}

pub(super) fn spawn_batch(
  mut ctx: StreamCtx,
  url: Result<url::Url, ProviderError>,
  key: impl FnOnce() -> Result<Option<String>, ProviderError> + Send + 'static,
) {
  tauri::async_runtime::spawn(async move {
    let cancellation = ctx.cancel.clone();
    let result = tokio::select! {
      biased;
      _ = cancellation.cancelled() => return,
      result = async {transcribe(&mut ctx, url?, key()?).await} => result,
    };
    match result {
      Ok(text) => {
        if !text.trim().is_empty() {
          ctx.emit(SttEvent::Final(text)).await;
        }
        ctx.emit(SttEvent::Finalized).await;
      }
      Err(e) => ctx.emit(SttEvent::Failed(e)).await,
    }
  });
}

fn recording_error(_: impl std::fmt::Display) -> ProviderError {
  ProviderError::Protocol("Could not stage audio for transcription.".into())
}

async fn transcribe(ctx: &mut StreamCtx, url: url::Url, key: Option<String>) -> Result<String, ProviderError> {
  let mut file = tempfile::tempfile().map_err(recording_error)?;
  let mut wav =
    hound::WavWriter::new(BufWriter::new(&mut file), crate::audio::recording::wav_spec()).map_err(recording_error)?;
  ctx.emit(SttEvent::Connected).await;
  loop {
    match ctx.audio.recv().await {
      Some(AudioMsg::Pcm(samples)) => {
        for sample in samples {
          wav.write_sample(sample).map_err(recording_error)?;
        }
      }
      Some(AudioMsg::Finish) => break,
      None => return Err(ProviderError::Protocol("Recording interrupted.".into())),
    }
  }
  if wav.duration() == 0 {
    return Ok(String::new());
  }
  wav.finalize().map_err(recording_error)?;
  ctx.emit(SttEvent::BatchProcessing).await;
  file.rewind().map_err(recording_error)?;
  let len = file.metadata().map_err(recording_error)?.len();
  let part = Part::stream_with_length(tokio::fs::File::from_std(file), len);
  upload(url, key, &ctx.options.model, &ctx.options.language, part).await
}

async fn upload(
  url: url::Url,
  key: Option<String>,
  model: &str,
  language: &str,
  audio: Part,
) -> Result<String, ProviderError> {
  let audio = audio
    .file_name("dictation.wav")
    .mime_str("audio/wav")
    .map_err(recording_error)?;
  let mut form = Form::new().text("model", model.to_owned()).part("file", audio);
  if language != "multi" {
    form = form.text("language", language.split('-').next().unwrap_or(language).to_owned());
  }
  let client = custom::client(Duration::from_millis(super::FINALIZE_LIMIT_MS)).map_err(|_| ProviderError::Network)?;
  let mut req = client.post(url).multipart(form);
  if let Some(key) = key {
    req = req.bearer_auth(key);
  }
  let response = req.send().await.map_err(|e| {
    if e.is_timeout() {
      ProviderError::Timeout
    } else {
      ProviderError::Network
    }
  })?;
  if !response.status().is_success() {
    return Err(ProviderError::from_status(response.status().as_u16()));
  }
  #[derive(serde::Deserialize)]
  struct Transcript {
    text: String,
  }
  response
    .json::<Transcript>()
    .await
    .map(|r| r.text)
    .map_err(|_| ProviderError::Protocol("Expected a JSON transcription with a text field.".into()))
}

/// Exercise the saved model using generated silence. No microphone or History data is read.
pub async fn test_connection(config: &Connection, key: Option<String>) -> Result<(), ProviderError> {
  let url = config
    .endpoint(Operation::Speech)
    .map_err(|e| ProviderError::Protocol(e.into()))?;
  let mut bytes = std::io::Cursor::new(Vec::new());
  let mut wav = hound::WavWriter::new(&mut bytes, crate::audio::recording::wav_spec()).map_err(recording_error)?;
  for _ in 0..SAMPLE_RATE {
    wav.write_sample(0i16).map_err(recording_error)?;
  }
  wav.finalize().map_err(recording_error)?;
  upload(url, key, &config.model, "multi", Part::bytes(bytes.into_inner()))
    .await
    .map(|_| ())
}

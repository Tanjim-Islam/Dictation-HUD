//! Where meeting audio lives: `<root>/<meeting id>/take-<n>.<channel>.pcm` while recording and
//! `.opus` after. Paths are built from a validated id and checked to stay inside `root`. This
//! folder is separate from dictation recordings, whose startup recovery would otherwise adopt
//! these files as dictations.

use std::path::{Path, PathBuf};

use crate::db::meetings::{CHANNEL_MIC, CHANNEL_SYSTEM};

pub const CHANNELS: [&str; 2] = [CHANNEL_MIC, CHANNEL_SYSTEM];

#[derive(Debug, Clone)]
pub struct MeetingStore {
  root: PathBuf,
}

fn valid_id(id: &str) -> bool {
  uuid::Uuid::parse_str(id).is_ok()
}

fn valid_channel(channel: &str) -> bool {
  CHANNELS.contains(&channel)
}

/// `take-<n>.<mic|system>.<pcm|opus|opus.part>`: the only files this module creates or deletes.
fn is_audio_file(name: &str) -> bool {
  let Some(rest) = name.strip_prefix("take-") else {
    return false;
  };
  let mut parts = rest.splitn(3, '.');
  let (Some(n), Some(channel), Some(ext)) = (parts.next(), parts.next(), parts.next()) else {
    return false;
  };
  !n.is_empty()
    && n.bytes().all(|b| b.is_ascii_digit())
    && valid_channel(channel)
    && matches!(ext, "pcm" | "opus" | "opus.part")
}

impl MeetingStore {
  pub fn new(root: impl Into<PathBuf>) -> Self {
    Self { root: root.into() }
  }

  pub fn root(&self) -> &Path {
    &self.root
  }

  pub fn dir(&self, id: &str) -> Option<PathBuf> {
    valid_id(id).then(|| self.root.join(id))
  }

  fn file(&self, id: &str, take: i64, channel: &str, ext: &str) -> Option<PathBuf> {
    (take >= 0 && valid_channel(channel))
      .then(|| self.dir(id))
      .flatten()
      .map(|d| d.join(format!("take-{take}.{channel}.{ext}")))
  }

  pub fn staging(&self, id: &str, take: i64, channel: &str) -> Option<PathBuf> {
    self.file(id, take, channel, "pcm")
  }

  pub fn archive(&self, id: &str, take: i64, channel: &str) -> Option<PathBuf> {
    self.file(id, take, channel, "opus")
  }

  /// True only for an existing path strictly inside the meetings root.
  pub fn contains(&self, path: &Path) -> bool {
    let (Ok(root), Ok(p)) = (self.root.canonicalize(), path.canonicalize()) else {
      return false;
    };
    p.starts_with(&root) && p != root
  }

  /// Deletes a meeting's audio files (and its folder when nothing else is in it). Returns the
  /// bytes freed. Files this module did not create are left alone.
  pub fn remove(&self, id: &str) -> std::io::Result<u64> {
    let Some(dir) = self.dir(id) else {
      return Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "invalid meeting id",
      ));
    };
    if !dir.exists() {
      return Ok(0);
    }
    if !self.contains(&dir) {
      tracing::warn!(meeting = id, "refusing to delete a folder outside the meetings folder");
      return Ok(0);
    }
    let mut freed = 0;
    for entry in std::fs::read_dir(&dir)?.flatten() {
      let path = entry.path();
      let ours = path.file_name().and_then(|n| n.to_str()).is_some_and(is_audio_file);
      if !ours || !path.is_file() || !self.contains(&path) {
        continue;
      }
      freed += entry.metadata().map(|m| m.len()).unwrap_or(0);
      std::fs::remove_file(&path)?;
    }
    // Fails when something else is inside, which is then kept.
    let _ = std::fs::remove_dir(&dir);
    Ok(freed)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn store() -> (MeetingStore, PathBuf) {
    let root = std::env::temp_dir().join(format!("dh-meetings-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    (MeetingStore::new(&root), root)
  }

  #[test]
  fn paths_need_a_uuid_a_known_channel_and_a_take_number() {
    let (s, root) = store();
    let id = uuid::Uuid::new_v4().to_string();
    assert!(s.staging("../../Windows", 0, "mic").is_none());
    assert!(s.staging(&id, 0, "../x").is_none());
    assert!(s.staging(&id, -1, "mic").is_none());
    assert_eq!(
      s.staging(&id, 2, "system").unwrap(),
      root.join(&id).join("take-2.system.pcm")
    );
    assert_eq!(
      s.archive(&id, 0, "mic").unwrap(),
      root.join(&id).join("take-0.mic.opus")
    );
    let _ = std::fs::remove_dir_all(root);
  }

  #[test]
  fn remove_deletes_only_its_own_audio_files() {
    let (s, root) = store();
    let id = uuid::Uuid::new_v4().to_string();
    let dir = s.dir(&id).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
      "take-0.mic.opus",
      "take-0.system.opus",
      "take-1.mic.pcm",
      "take-1.mic.opus.part",
    ] {
      std::fs::write(dir.join(name), b"1234").unwrap();
    }
    std::fs::write(dir.join("notes.txt"), b"keep").unwrap();
    assert_eq!(s.remove(&id).unwrap(), 16);
    assert!(dir.join("notes.txt").exists(), "unknown files are never deleted");
    assert!(!dir.join("take-0.mic.opus").exists());
    std::fs::remove_file(dir.join("notes.txt")).unwrap();
    assert_eq!(s.remove(&id).unwrap(), 0);
    assert!(!dir.exists(), "an empty meeting folder is removed");
    assert_eq!(s.remove(&id).unwrap(), 0, "removing twice is fine");
    assert!(s.remove("not-a-uuid").is_err());
    let _ = std::fs::remove_dir_all(root);
  }

  #[test]
  fn audio_file_names_are_strict() {
    assert!(is_audio_file("take-0.mic.pcm"));
    assert!(is_audio_file("take-12.system.opus"));
    assert!(is_audio_file("take-3.mic.opus.part"));
    for bad in [
      "take-.mic.pcm",
      "take-x.mic.pcm",
      "take-0.other.pcm",
      "take-0.mic.wav",
      "dictation.db",
      "take-0.mic",
    ] {
      assert!(!is_audio_file(bad), "{bad}");
    }
  }

  #[test]
  fn contains_rejects_paths_outside_the_root() {
    let (s, root) = store();
    let outside = std::env::temp_dir().join(format!("dh-outside-{}", uuid::Uuid::new_v4()));
    std::fs::write(&outside, b"x").unwrap();
    assert!(!s.contains(&outside));
    assert!(!s.contains(&root), "the root itself is not a deletable entry");
    assert!(!s.contains(&root.join("..").join(outside.file_name().unwrap())));
    let _ = std::fs::remove_file(outside);
    let _ = std::fs::remove_dir_all(root);
  }
}

//! Local speech to text: model catalog, model store, downloads, linking, and the helper client.

pub mod catalog;
pub mod client;
pub mod commands;
pub mod download;
pub mod link;
pub mod store;

/// Free physical memory, used to refuse a model that cannot fit before trying to load it.
#[cfg(windows)]
pub fn available_memory() -> Option<u64> {
  use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
  let mut s = MEMORYSTATUSEX {
    dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
    ..Default::default()
  };
  unsafe { GlobalMemoryStatusEx(&mut s) }.ok()?;
  Some(s.ullAvailPhys)
}

#[cfg(target_os = "macos")]
pub fn available_memory() -> Option<u64> {
  extern "C" {
    fn dh_available_memory() -> u64;
  }
  let bytes = unsafe { dh_available_memory() };
  (bytes > 0).then_some(bytes)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn available_memory() -> Option<u64> {
  None
}

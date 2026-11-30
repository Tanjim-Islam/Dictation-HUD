//! Temporarily replace the system clipboard for a paste. Hold independent copies of all
//! formats and restore only while our clipboard generation is still current.
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::{STGMEDIUM, STGMEDIUM_0, TYMED_ENHMF, TYMED_GDI, TYMED_HGLOBAL, TYMED_MFPICT};
use windows::Win32::System::DataExchange::{
  CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
  GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{OleDuplicateData, ReleaseStgMedium, CLIPBOARD_FORMAT};

struct Open;
impl Open {
  fn acquire(owner: usize) -> Option<Self> {
    for _ in 0..12 {
      if unsafe { OpenClipboard(HWND(owner as _)) }.is_ok() {
        return Some(Self);
      }
      std::thread::sleep(Duration::from_millis(20));
    }
    None
  }
}
impl Drop for Open {
  fn drop(&mut self) {
    unsafe {
      let _ = CloseClipboard();
    }
  }
}

// Copies belong to us until SetClipboardData transfers them to Windows. Store handles as
// integers so the delayed restoration can move the owned copies to its worker.
struct Data {
  format: u32,
  handle: usize,
}
impl Drop for Data {
  fn drop(&mut self) {
    if self.handle == 0 {
      return;
    }
    let medium = match self.format {
      2 | 9 | 0x82 => TYMED_GDI,
      3 | 0x83 => TYMED_MFPICT,
      14 | 0x8e => TYMED_ENHMF,
      _ => TYMED_HGLOBAL,
    };
    unsafe {
      ReleaseStgMedium(&mut STGMEDIUM {
        tymed: medium.0 as u32,
        u: STGMEDIUM_0 {
          hGlobal: HGLOBAL(self.handle as _),
        },
        ..Default::default()
      });
    }
  }
}
impl Data {
  fn publish(&mut self) -> Option<()> {
    unsafe {
      SetClipboardData(self.format, HANDLE(self.handle as _)).ok()?;
    }
    self.handle = 0;
    Some(())
  }
  fn text(text: &str) -> Option<Self> {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
      let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
      let data = Self {
        format: 13,
        handle: mem.0 as usize,
      };
      let ptr = GlobalLock(mem).cast::<u16>();
      if ptr.is_null() {
        return None;
      }
      ptr.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
      let _ = GlobalUnlock(mem);
      Some(data)
    }
  }
}

fn snapshot(_open: &Open) -> Option<Vec<Data>> {
  let mut data = Vec::new();
  let mut format = 0;
  loop {
    unsafe {
      SetLastError(ERROR_SUCCESS);
      format = EnumClipboardFormats(format);
      if format == 0 {
        return (GetLastError() == ERROR_SUCCESS).then_some(data);
      }
      // Owner-display and private handle types depend on their originating window.
      if format == 0x80 || (0x200..=0x3ff).contains(&format) {
        return None;
      }
      let copy = OleDuplicateData(
        GetClipboardData(format).ok()?,
        CLIPBOARD_FORMAT(format as u16),
        GMEM_MOVEABLE,
      );
      if copy.is_invalid() {
        return None;
      }
      data.push(Data {
        format,
        handle: copy.0 as usize,
      });
    }
  }
}

struct Pending {
  sequence: u32,
  original: Vec<Data>,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn put_back(original: &mut [Data]) {
  if unsafe { EmptyClipboard() }.is_ok() {
    for entry in original {
      if entry.publish().is_none() {
        tracing::warn!("clipboard format restoration failed");
      }
    }
  }
}

pub fn publish(app: &AppHandle, text: &str) -> Option<(usize, u32)> {
  let owner = app.get_webview_window("main")?.hwnd().ok()?.0 as usize;
  let mut new_text = Data::text(text)?;
  let mut pending = PENDING.lock().ok()?;
  let open = Open::acquire(owner)?;
  let current = unsafe { GetClipboardSequenceNumber() };
  let owns_current = unsafe { GetClipboardOwner() }.is_ok_and(|h| h.0 as usize == owner);
  // Keep the original through consecutive pastes, unless another program wrote new data.
  let chained = owns_current && pending.as_ref().is_some_and(|p| p.sequence == current);
  let saved = if chained { None } else { Some(snapshot(&open)?) };
  unsafe {
    EmptyClipboard().ok()?;
  }
  let mut original = match saved {
    Some(data) => data,
    None => pending.take()?.original,
  };
  if new_text.publish().is_none() {
    put_back(&mut original);
    return None;
  }
  drop(open);
  let sequence = unsafe { GetClipboardSequenceNumber() };
  *pending = Some(Pending { sequence, original });
  Some((owner, sequence))
}

pub fn restore_later(owner: usize, sequence: u32) {
  std::thread::spawn(move || {
    std::thread::sleep(Duration::from_millis(900));
    for _ in 0..20 {
      let Ok(mut slot) = PENDING.lock() else { return };
      if slot.as_ref().is_none_or(|p| p.sequence != sequence) {
        return;
      }
      if let Some(_open) = Open::acquire(owner) {
        if let Some(mut pending) = slot.take() {
          if unsafe { GetClipboardSequenceNumber() } == sequence
            && unsafe { GetClipboardOwner() }.is_ok_and(|h| h.0 as usize == owner)
          {
            put_back(&mut pending.original);
          }
        }
        return;
      }
      drop(slot);
      std::thread::sleep(Duration::from_millis(100));
    }
    tracing::warn!("clipboard remained busy during restoration");
  });
}

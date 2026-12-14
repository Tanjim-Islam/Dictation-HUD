//! Debug builds only: a control socket that lets tests drive the real app.
//!
//! macOS has no WebDriver for WKWebView, so tests talk to a Unix socket named by
//! `DICTATION_TEST_CONTROL`. Each connection sends one JSON line and gets one back:
//! - `{"window": "main", "js": "..."}` runs the body of an async function in that window and
//!   returns `{"ok": true, "value": <what it returned, as JSON text>}`.
//! - `{"window": "notepad", "native": true}` returns AppKit facts about the window (frame,
//!   screen, level, key, kept out of capture, collection behavior, active app).
//! - `{"window": "main", "terminate": true}` asks AppKit to quit, as Command-Q does.
//!
//! Release builds do not contain this module.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc;
use std::time::Duration;

use tauri::{AppHandle, Manager};

#[derive(serde::Deserialize)]
struct Request {
  window: String,
  #[serde(default)]
  js: String,
  #[serde(default)]
  native: bool,
  #[serde(default)]
  terminate: bool,
}

type Done = extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, bool);

extern "C" {
  fn dh_qa_eval(
    webview: *mut std::ffi::c_void,
    script: *const std::ffi::c_char,
    done: Done,
    ctx: *mut std::ffi::c_void,
  );
  fn dh_qa_window(window: *mut std::ffi::c_void, out: *mut std::ffi::c_char, size: usize);
  fn dh_qa_terminate();
}

extern "C" fn finished(ctx: *mut std::ffi::c_void, text: *const std::ffi::c_char, ok: bool) {
  let tx = unsafe { Box::from_raw(ctx as *mut mpsc::Sender<(bool, String)>) };
  let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
  let _ = tx.send((ok, text));
}

fn reply(ok: bool, value: String) -> String {
  serde_json::json!({ "ok": ok, "value": value }).to_string()
}

fn handle(app: &AppHandle, line: &str) -> String {
  let req: Request = match serde_json::from_str(line) {
    Ok(r) => r,
    Err(e) => return reply(false, format!("bad request: {e}")),
  };
  let Some(win) = app.get_webview_window(&req.window) else {
    return reply(false, format!("no window {}", req.window));
  };
  if req.terminate {
    unsafe { dh_qa_terminate() };
    return reply(true, "terminating".into());
  }
  if req.native {
    let Ok(ptr) = win.ns_window() else {
      return reply(false, "no native window".into());
    };
    let mut buf = vec![0 as std::ffi::c_char; 2048];
    unsafe { dh_qa_window(ptr, buf.as_mut_ptr(), buf.len()) };
    let text = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
      .to_string_lossy()
      .into_owned();
    return reply(true, text);
  }
  let body = format!(
    "const __r = await (async () => {{ {} }})(); return JSON.stringify(__r === undefined ? null : __r);",
    req.js
  );
  let Ok(script) = std::ffi::CString::new(body) else {
    return reply(false, "script contains a NUL byte".into());
  };
  let (tx, rx) = mpsc::channel::<(bool, String)>();
  let sent = win.with_webview(move |w| {
    let ctx = Box::into_raw(Box::new(tx)) as *mut std::ffi::c_void;
    unsafe { dh_qa_eval(w.inner(), script.as_ptr(), finished, ctx) };
  });
  if sent.is_err() {
    return reply(false, "webview unavailable".into());
  }
  match rx.recv_timeout(Duration::from_secs(600)) {
    Ok((ok, text)) => reply(ok, text),
    Err(_) => reply(false, "timed out".into()),
  }
}

fn serve(app: AppHandle, stream: UnixStream) {
  let mut reader = BufReader::new(match stream.try_clone() {
    Ok(s) => s,
    Err(_) => return,
  });
  let mut line = String::new();
  if reader.read_line(&mut line).is_err() {
    return;
  }
  let answer = handle(&app, line.trim());
  let mut stream = stream;
  let _ = writeln!(stream, "{answer}");
}

/// Starts the socket when `DICTATION_TEST_CONTROL` names a path.
pub fn start(app: &AppHandle) {
  let Some(path) = std::env::var_os("DICTATION_TEST_CONTROL") else {
    return;
  };
  let _ = std::fs::remove_file(&path);
  let listener = match UnixListener::bind(&path) {
    Ok(l) => l,
    Err(e) => {
      tracing::warn!(error = %e, "test control socket unavailable");
      return;
    }
  };
  tracing::info!("test control socket listening");
  let app = app.clone();
  let _ = std::thread::Builder::new().name("qa-control".into()).spawn(move || {
    for stream in listener.incoming().flatten() {
      let app = app.clone();
      let _ = std::thread::Builder::new()
        .name("qa-request".into())
        .spawn(move || serve(app, stream));
    }
  });
}

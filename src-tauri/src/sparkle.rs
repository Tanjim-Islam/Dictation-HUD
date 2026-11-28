//! Forward Sparkle user-driver state to the main window.
#[tauri::command]
pub async fn sparkle_update(app: tauri::AppHandle, install: bool) -> Result<(), String> {
  #[cfg(target_os = "macos")]
  {
    use std::ffi::{c_char, CStr};
    use std::sync::OnceLock;
    use tauri::Emitter;
    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
    extern "C" fn event(status: *const c_char, detail: *const c_char, progress: i32) {
      let status = unsafe { CStr::from_ptr(status) }.to_string_lossy();
      let detail = (!detail.is_null()).then(|| unsafe { CStr::from_ptr(detail) }.to_string_lossy());
      if let Some(app) = APP.get() {
        let _ = app.emit_to(
          "main",
          "sparkle://state",
          serde_json::json!({"status":status,"version":detail,"message":detail,"progress":progress}),
        );
      }
    }
    extern "C" {
      fn dh_update(install: bool, callback: extern "C" fn(*const c_char, *const c_char, i32));
    }
    APP.get_or_init(|| app.clone());
    app
      .run_on_main_thread(move || unsafe { dh_update(install, event) })
      .map_err(|e| e.to_string())
  }
  #[cfg(not(target_os = "macos"))]
  {
    let _ = (app, install);
    Err("Sparkle requires macOS.".into())
  }
}

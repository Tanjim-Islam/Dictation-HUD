fn main() {
  #[cfg(target_os = "macos")]
  {
    let mut build = cc::Build::new();
    for file in ["Target", "Sparkle", "Audio", "Pasteboard"] {
      let path = format!("macos/{file}.m");
      println!("cargo:rerun-if-changed={path}");
      build.file(path);
    }
    build
      .flag("-fobjc-arc")
      .flag("-mmacosx-version-min=14.2")
      .flag("-Ftarget/sparkle")
      .compile("dictation_mac");
    for framework in ["AppKit", "ApplicationServices", "AVFoundation", "CoreAudio"] {
      println!("cargo:rustc-link-lib=framework={framework}");
    }
  }
  // Declaring app commands makes Tauri require a permission per command, so each window's
  // capability lists exactly what it may invoke (see capabilities/*.json).
  let commands: &[&str] = &[
    "sparkle_update",
    "drag_main_toolbar",
    "session_intent",
    "session_snapshot",
    "set_hotkey",
    "get_hotkey",
    "get_shortcut",
    "set_shortcut",
    "quick_paste",
    "drafts_list",
    "draft_create",
    "draft_activate",
    "draft_edit",
    "draft_delete",
    "draft_paste",
    "history_choose_version",
    "history_fix",
    "set_autostart",
    "get_autostart",
    "get_settings",
    "update_settings",
    "save_custom_connection",
    "providers_overview",
    "set_provider_key",
    "clear_provider_key",
    "test_provider",
    "list_refine_models",
    "local_llm_status",
    "local_llm_start",
    "local_llm_pull",
    "local_llm_cancel_pull",
    "local_stt_models",
    "local_stt_download",
    "local_stt_cancel",
    "local_stt_remove",
    "local_stt_link",
    "local_stt_folder",
    "local_stt_choose_folder",
    "local_stt_reset_folder",
    "elevenlabs_pool_view",
    "elevenlabs_pool_add",
    "elevenlabs_pool_import",
    "elevenlabs_pool_remove",
    "elevenlabs_pool_clear",
    "elevenlabs_pool_set_multi",
    "elevenlabs_pool_refresh",
    "elevenlabs_pool_watch",
    "audio_devices",
    "history_list",
    "history_detail",
    "history_audio",
    "history_copy",
    "history_retry",
    "history_recover",
    "history_retry_refinement",
    "history_export_wav",
    "history_show_export",
    "history_delete",
    "history_storage",
    "insights",
    "home_stats",
    "dictionary_list",
    "dictionary_add",
    "dictionary_update",
    "dictionary_delete",
    "dictionary_accept",
    "dictionary_import",
    "snippets_list",
    "snippets_add",
    "snippets_update",
    "snippets_delete",
  ];
  tauri_build::try_build(
    tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(commands)),
  )
  .expect("failed to run tauri-build");
}

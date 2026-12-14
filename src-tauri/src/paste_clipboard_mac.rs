use tauri::AppHandle;

extern "C" {
  fn dh_publish_paste(bytes: *const u8, length: usize) -> isize;
  fn dh_restore_paste_later(generation: isize);
}

pub fn publish(_: &AppHandle, text: &str) -> Option<((), isize)> {
  let generation = unsafe { dh_publish_paste(text.as_ptr(), text.len()) };
  (generation >= 0).then_some(((), generation))
}

pub fn restore_later(_: (), generation: isize) {
  unsafe { dh_restore_paste_later(generation) }
}

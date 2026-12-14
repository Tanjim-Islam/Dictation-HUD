//! Local cursor-boundary formatting. Surrounding text is never stored or sent to a provider.

#[derive(Clone, Default, Debug, serde::Deserialize)]
pub struct CursorContext {
  pub before: String,
  pub after: String,
  pub focus_id: Vec<i32>,
}

fn word(c: char) -> bool {
  c.is_alphanumeric()
}
fn unspaced(c: char) -> bool {
  matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0x0e00..=0x0e7f)
}
fn needs_space(a: char, b: char) -> bool {
  !unspaced(a)
    && !unspaced(b)
    && ((word(a) && word(b)) || (matches!(a, '.' | '!' | '?' | ',' | ';' | ':' | ')' | ']') && word(b)))
}

pub fn adapt(text: &str, context: &CursorContext, literal_edges: (bool, bool)) -> String {
  if text.is_empty() {
    return String::new();
  }
  let mut out = text.to_string();
  let left = context.before.chars().next_back();
  let right = context.after.chars().next();
  let previous = context.before.trim_end().chars().next_back();
  let sentence_start = previous.is_none_or(|c| matches!(c, '.' | '!' | '?' | '。' | '।')) || left == Some('\n');
  let first_word = out
    .split_whitespace()
    .next()
    .unwrap_or("")
    .trim_matches(|c: char| !c.is_alphanumeric());
  // Only known sentence starters are lowercased. Names, acronyms, code and brand casing stay.
  let lowerable = [
    "The", "This", "That", "These", "Those", "A", "An", "We", "You", "He", "She", "It", "They", "Please", "Here",
    "There", "Hello", "Thanks", "And", "But", "So", "My", "Our", "Your",
  ];
  if let Some(first) = out.chars().next().filter(|c| c.is_alphabetic() && !literal_edges.0) {
    if sentence_start
      && first.is_lowercase()
      && first_word.chars().all(|c| c.is_alphabetic() || c == '\'')
      && !first_word.chars().skip(1).any(char::is_uppercase)
    {
      out.replace_range(..first.len_utf8(), &first.to_uppercase().collect::<String>());
    } else if !sentence_start && lowerable.contains(&first_word) {
      out.replace_range(..first.len_utf8(), &first.to_lowercase().collect::<String>());
    }
  }
  let next = context.after.trim_start().chars().next();
  if let Some(last) = out.chars().next_back().filter(|_| !literal_edges.1) {
    let duplicate = matches!(last, '.' | ',' | '!' | '?' | ';' | ':' | '।' | '。') && next == Some(last);
    let continuing = last == '.' && next.is_some_and(|c| c.is_lowercase() || matches!(c, ',' | ';' | ':'));
    if duplicate || continuing {
      out.pop();
    }
  }
  if left.zip(out.chars().next()).is_some_and(|(a, b)| needs_space(a, b)) {
    out.insert(0, ' ');
  }
  if out
    .chars()
    .next_back()
    .zip(right)
    .is_some_and(|(a, b)| needs_space(a, b))
  {
    out.push(' ');
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  fn join(before: &str, text: &str, after: &str) -> String {
    format!(
      "{before}{}{after}",
      adapt(
        text,
        &CursorContext {
          before: before.into(),
          after: after.into(),
          ..Default::default()
        },
        (false, false)
      )
    )
  }
  #[test]
  fn cursor_spacing_case_and_punctuation() {
    assert_eq!(
      join("I think", "The plan works.", " well."),
      "I think the plan works well."
    );
    assert_eq!(join("Hello. ", "thanks for waiting.", ""), "Hello. Thanks for waiting.");
    assert_eq!(join("", "Hello.", "."), "Hello.");
    assert_eq!(join("Use ", "Rust", "today"), "Use Rust today");
    assert_eq!(join("I met ", "Alice", " yesterday."), "I met Alice yesterday.");
    assert_eq!(join("Use ", "NASA", ""), "Use NASA");
    assert_eq!(join("", "iPhone", ""), "iPhone");
    assert_eq!(join("", "user@example.com", ""), "user@example.com");
    assert_eq!(join("", "https://example.com", ""), "https://example.com");
    assert_eq!(join("(", "hello", ")"), "(hello)");
    assert_eq!(join("Hello ", "world", "!"), "Hello world!");
  }
  #[test]
  fn preserves_line_breaks_and_unicode() {
    assert_eq!(join("One\n", "two\n\n", "Three"), "One\nTwo\n\nThree");
    assert_eq!(join("আমি", "বাংলা", "বলি"), "আমি বাংলা বলি");
    assert_eq!(join("你好", "世界", "。"), "你好世界。");
    assert_eq!(join("left", "", "right"), "leftright");
  }
  #[test]
  fn literal_snippet_boundaries_keep_their_exact_case_and_punctuation() {
    let context = CursorContext {
      before: "Hello. ".into(),
      after: "today".into(),
      ..Default::default()
    };
    assert_eq!(adapt("hello.", &context, (true, true)), "hello. ");
    assert_eq!(adapt("hello.", &context, (false, false)), "Hello ");
  }
}

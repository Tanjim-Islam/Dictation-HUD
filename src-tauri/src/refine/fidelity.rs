//! Check proposed edits against the actual dictation before they can enter History or delivery.
//! Match each line in order. No overlap score or list of assistant phrases can establish this.

#[derive(Debug)]
struct Word<'a> {
  text: &'a str,
  question: bool,
}

fn question(c: char) -> bool {
  matches!(c, '?' | '？' | '؟')
}

fn formatting(c: char) -> bool {
  matches!(
    c,
    '.' | ',' | ':' | ';' | '!' | '?' | '…' | '。' | '，' | '！' | '？' | '、' | '؛' | '،' | '؟' | '।'
  )
}

fn literal(s: &str) -> bool {
  s.contains(['/', '\\', '@', '_', '`', '#', '$', '=', '<', '>', '|', '&'])
}

fn words(line: &str, code: bool) -> Vec<Word<'_>> {
  let mut words: Vec<Word<'_>> = Vec::new();
  for chunk in line.split([' ', '\t', '\u{a0}']).filter(|s| !s.is_empty()) {
    // A changed URL, path or expression cannot be justified as sentence punctuation.
    if literal(chunk) {
      words.push(Word {
        text: chunk,
        question: false,
      });
    } else {
      read_chunk(chunk, code, &mut words);
    }
  }
  words
}

fn read_chunk<'a>(line: &'a str, code: bool, words: &mut Vec<Word<'a>>) {
  let mut start = 0;
  let mut previous = None;
  let mut chars = line.char_indices().peekable();
  while let Some((i, c)) = chars.next() {
    let next = chars.peek().map(|(_, n)| *n);
    // An internal dot in a name or punctuation in a number is part of the literal.
    let internal = match (previous, next) {
      (_, Some(n)) if c == '.' && n.is_numeric() => true,
      (Some(p), Some(n)) if c == '.' => char::is_ascii_alphanumeric(&p) && n.is_ascii_alphanumeric(),
      (Some(p), Some(n)) if matches!(c, ',' | ':') => char::is_numeric(p) && n.is_numeric(),
      _ => false,
    };
    let editable = formatting(c) && !(code && matches!(c, ';' | ':' | '!'));
    // Preserve individual Han characters and kana across inserted sentence punctuation.
    let standalone = matches!(c, '"' | '“' | '”' | '«' | '»' | '\u{3040}'..='\u{30ff}' |
      '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{2fa1f}');
    if standalone || (editable && !internal) {
      if start < i {
        words.push(Word {
          text: &line[start..i],
          question: false,
        });
      }
      if question(c) {
        if let Some(last) = words.last_mut() {
          last.question = true;
        }
      }
      if standalone {
        words.push(Word {
          text: &line[i..i + c.len_utf8()],
          question: false,
        });
      }
      start = i + c.len_utf8();
    }
    previous = Some(c);
  }
  if start < line.len() {
    words.push(Word {
      text: &line[start..],
      question: false,
    });
  }
}

fn equivalent(source: &str, proposed: &str) -> bool {
  if source == proposed {
    return true;
  }
  // Symbols, paths, numbers, placeholders and identifiers with internal capitals are literal.
  let plain = |c: char| c.is_alphabetic() || matches!(c, '\'' | '’');
  if !source.chars().all(plain) || !proposed.chars().all(plain) {
    return false;
  }
  if source.chars().skip(1).any(char::is_uppercase) {
    return false;
  }
  let lower = |s: &str| s.to_lowercase().replace('’', "'");
  let source = lower(source);
  let proposed = lower(proposed);
  if source == proposed {
    return true;
  }
  // Only unambiguous missing apostrophes. "well" and "we'll", for example, are different words.
  matches!(
    proposed.as_str(),
    "i'm"
      | "i've"
      | "you're"
      | "they're"
      | "we've"
      | "you've"
      | "they've"
      | "you'll"
      | "they'll"
      | "doesn't"
      | "don't"
      | "didn't"
      | "isn't"
      | "aren't"
      | "wasn't"
      | "weren't"
      | "hasn't"
      | "haven't"
      | "hadn't"
      | "couldn't"
      | "shouldn't"
      | "wouldn't"
  ) && proposed.replace('\'', "") == source
}

fn removable(words: &[Word<'_>], i: usize) -> bool {
  let word = &words[i];
  if word.question {
    return false;
  }
  let filler = ["um", "uh", "umm", "uhh", "erm"]
    .iter()
    .any(|f| word.text.eq_ignore_ascii_case(f));
  let repeated = i > 0
    && !words[i - 1].question
    && word.text.eq_ignore_ascii_case(words[i - 1].text)
    && ["i", "we", "the", "to", "a", "what", "you", "it"]
      .iter()
      .any(|w| word.text.eq_ignore_ascii_case(w));
  filler || repeated
}

// A small set of spelling repairs with an explicit grammatical cue. Dictionary corrections
// and preferred spellings are already applied to the transcript before this check.
fn contextual_spelling(input: &[Word<'_>], i: usize, proposed: &str) -> bool {
  let source = input[i].text;
  if !["their", "there", "they're", "your"]
    .iter()
    .any(|w| source.eq_ignore_ascii_case(w))
  {
    return false;
  }
  let proposed = proposed.to_ascii_lowercase().replace('’', "'");
  if proposed == "there" && i > 0 && input[i - 1].text.eq_ignore_ascii_case("over") {
    return source.eq_ignore_ascii_case("their") || source.eq_ignore_ascii_case("they're");
  }
  if !input.get(i + 1).is_some_and(|next| {
    ["going", "doing", "asking", "waiting"]
      .iter()
      .any(|w| next.text.eq_ignore_ascii_case(w))
  }) {
    return false;
  }
  (proposed == "they're" && (source.eq_ignore_ascii_case("their") || source.eq_ignore_ascii_case("there")))
    || (proposed == "you're" && source.eq_ignore_ascii_case("your"))
}

fn faithful_line(source: &str, proposed: &str, code: bool) -> bool {
  if source == proposed {
    return true;
  }
  let input = words(source, code);
  let output = words(proposed, code);
  if input.is_empty() || output.is_empty() {
    return false;
  }
  let mut i = 0;
  for word in output {
    loop {
      let Some(original) = input.get(i) else { return false };
      if (!original.question || word.question)
        && (equivalent(original.text, word.text) || (!code && contextual_spelling(&input, i, word.text)))
      {
        i += 1;
        break;
      }
      if !removable(&input, i) {
        return false;
      }
      i += 1;
    }
  }
  (i..input.len()).all(|i| removable(&input, i))
}

pub(super) fn faithful(source: &str, proposed: &str, code: bool) -> bool {
  if source == proposed {
    return true;
  }
  if proposed.len() > source.len().saturating_mul(3).saturating_add(8) {
    return false;
  }
  let mut result = proposed.split('\n');
  source.split('\n').all(|a| {
    result.next().is_some_and(|b| {
      faithful_line(
        a.strip_suffix('\r').unwrap_or(a),
        b.strip_suffix('\r').unwrap_or(b),
        code,
      )
    })
  }) && result.next().is_none()
}

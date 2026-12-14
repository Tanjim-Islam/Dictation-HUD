// Pure helpers for the Notetaker views: transcript paragraphs, labels, and a small Markdown model.
import type { MeetingDetail, MeetingInterim, MeetingItem, MeetingLevel, MeetingSegment, MeetingTake } from '@/lib/api';

export const SPEAKER_ME = 'me';
export const SPEAKER_THEM = 'them';

export type Paragraph = {
  key: string;
  speaker: string;
  name: string;
  startMs: number;
  endMs: number;
  text: string;
  /** Words still being worked out while someone talks. They follow the text and can still change. */
  draft?: string;
  /** Segment ids behind this paragraph, in order. */
  ids: number[];
  take: number;
  edited: boolean;
};

const PARAGRAPH_GAP_MS = 30_000;
const PARAGRAPH_MAX_CHARS = 900;

const continues = (last: Paragraph | undefined, speaker: string, take: number, startMs: number): last is Paragraph =>
  !!last && last.speaker === speaker && last.take === take && startMs - last.endMs < PARAGRAPH_GAP_MS && last.text.length < PARAGRAPH_MAX_CHARS;

/** Joins a speaker's consecutive segments into readable paragraphs (same rules as the backend). */
export function paragraphs(segments: MeetingSegment[], speakers: Record<string, string>): Paragraph[] {
  const out: Paragraph[] = [];
  for (const s of segments) {
    const text = s.text.trim();
    if (!text) continue;
    const last = out[out.length - 1];
    if (continues(last, s.speaker, s.take, s.start_ms)) {
      last.text = `${last.text} ${text}`;
      last.endMs = Math.max(last.endMs, s.end_ms);
      last.ids.push(s.id);
      last.edited ||= s.edited;
      continue;
    }
    out.push({
      key: `p${s.id}`,
      speaker: s.speaker,
      name: speakerName(s.speaker, speakers),
      startMs: s.start_ms,
      endMs: s.end_ms,
      text,
      ids: [s.id],
      take: s.take,
      edited: s.edited,
    });
  }
  return out;
}

/** Puts a live segment where a reload would put it: by start time, then id. Text for an earlier
 * moment can arrive after text for a later one (the other side of the call, or a slow answer). */
export function placeSegment(segments: MeetingSegment[], segment: MeetingSegment): MeetingSegment[] {
  if (segments.some((s) => s.id === segment.id)) return segments;
  let at = segments.length;
  while (at > 0 && (segments[at - 1].start_ms > segment.start_ms || (segments[at - 1].start_ms === segment.start_ms && segments[at - 1].id > segment.id))) at--;
  return [...segments.slice(0, at), segment, ...segments.slice(at)];
}

/** Adds the words in progress to a live transcript, where they will land once they are final.
 * The paragraphs passed in are left as they are. */
export function withDrafts(paras: Paragraph[], drafts: MeetingInterim[], speakers: Record<string, string>): Paragraph[] {
  if (!drafts.length) return paras;
  const out = paras.slice();
  for (const d of [...drafts].sort((a, b) => a.key - b.key)) {
    const draft = d.text.trim();
    if (!draft) continue;
    const speaker = d.channel === 'mic' ? SPEAKER_ME : SPEAKER_THEM;
    const last = out[out.length - 1];
    if (continues(last, speaker, d.take, d.key) && !last.draft) {
      out[out.length - 1] = { ...last, draft };
    } else {
      out.push({ key: `draft-${d.channel}`, speaker, name: speakerName(speaker, speakers), startMs: d.key, endMs: d.key, text: '', draft, ids: [], take: d.take, edited: false });
    }
  }
  return out;
}

export function speakerName(key: string, speakers: Record<string, string>) {
  return speakers[key]?.trim() || (key === SPEAKER_ME ? 'You' : key === SPEAKER_THEM ? 'Them' : 'Speaker');
}

/** Colour slot for a speaker label: "me" and "them" are fixed, others cycle through six hues. */
export function speakerTone(key: string, speakers: Record<string, string>): string {
  if (key === SPEAKER_ME) return 'rgb(var(--you))';
  if (key === SPEAKER_THEM) return 'rgb(var(--ink))';
  const others = Object.keys(speakers)
    .filter((k) => k !== SPEAKER_ME && k !== SPEAKER_THEM)
    .sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const index = Math.max(0, others.indexOf(key));
  return `rgb(var(--sp-${index % 6}))`;
}

/** Speakers in the order they are offered: You, Them, then the ones the user added. */
export function speakerList(speakers: Record<string, string>) {
  const rank = (k: string) => (k === SPEAKER_ME ? 0 : k === SPEAKER_THEM ? 1 : 2);
  return Object.keys(speakers)
    .sort((a, b) => rank(a) - rank(b) || a.localeCompare(b, undefined, { numeric: true }))
    .map((key) => ({ key, name: speakerName(key, speakers) }));
}

/** "4:07", "68:18": minutes keep counting past the hour, as on a recorder. */
export function timer(ms: number) {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
}

/** "under a minute", "42 min", "1 h 5 min" */
export function durationLabel(ms: number) {
  const minutes = Math.floor((Math.max(0, ms) + 30_000) / 60_000);
  if (minutes === 0) return 'under a minute';
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  if (h === 0) return `${m} min`;
  return m === 0 ? `${h} h` : `${h} h ${m} min`;
}

/** A note's title, or a stand-in: "New note" until the meeting has been written up. */
export function noteTitle(note: { title: string; status?: string }) {
  return note.title.trim() || (note.status === 'recording' || note.status === 'processing' ? 'New note' : 'Untitled note');
}

/** What the background job is doing, in the user's words. */
export function stageLabel(note: Pick<MeetingItem, 'status' | 'stage' | 'progress'>): string | null {
  if (note.status === 'recording') return 'Recording';
  if (note.status !== 'processing' && !note.stage) return null;
  const pct = note.progress != null ? ` ${Math.round(Math.min(1, Math.max(0, note.progress)) * 100)}%` : '';
  switch (note.stage) {
    case 'saving':
      return 'Saving the recording';
    case 'transcribing':
      return `Improving the transcript${pct}`;
    case 'summarizing':
      return `Writing the summary${pct}`;
    default:
      return 'Finishing up';
  }
}

/** A transcript shorter than this gets no automatic summary (the same limit as the app's `SUMMARY_MIN_CHARS`). */
export const SUMMARY_MIN_CHARS = 300;

export function spokenChars(note: { segments: { text: string }[] }) {
  return note.segments.reduce((n, s) => n + s.text.length, 0);
}

/** A recording this short with nothing in it was most likely started by accident. */
export function looksAccidental(note: MeetingDetail) {
  return (
    !note.recording &&
    note.recorded_ms > 0 &&
    note.recorded_ms < 20_000 &&
    note.notes.trim() === '' &&
    note.title_source !== 'user' &&
    spokenChars(note) < 80
  );
}

/** Where recorded time was interrupted: the meeting time at which each later take starts. */
export function pauseMarks(takes: MeetingTake[]) {
  return takes.filter((t) => t.idx > 0 && t.offset_ms > 0).map((t) => t.offset_ms);
}

export function readMinutes(text: string) {
  const words = text.trim().split(/\s+/).filter(Boolean).length;
  return Math.max(1, Math.round(words / 220));
}

// A small Markdown model: enough for summaries and chat answers, rendered as React nodes
// (never as HTML).

export type Inline = { text: string; bold?: boolean; italic?: boolean; code?: boolean };
export type Block =
  | { type: 'p'; inline: Inline[] }
  | { type: 'h'; level: number; inline: Inline[] }
  | { type: 'ul' | 'ol'; items: Inline[][] }
  | { type: 'code'; text: string };

export function inline(text: string): Inline[] {
  const out: Inline[] = [];
  const pattern = /(`[^`\n]+`|\*\*[^*\n]+?\*\*|__[^_\n]+?__|\*[^*\s][^*\n]*?\*|(?<![\w_])_[^_\s][^_\n]*?_(?![\w_]))/g;
  let at = 0;
  for (const m of text.matchAll(pattern)) {
    const i = m.index ?? 0;
    if (i > at) out.push({ text: text.slice(at, i) });
    const token = m[0];
    if (token.startsWith('`')) out.push({ text: token.slice(1, -1), code: true });
    else if (token.startsWith('**') || token.startsWith('__')) out.push({ text: token.slice(2, -2), bold: true });
    else out.push({ text: token.slice(1, -1), italic: true });
    at = i + token.length;
  }
  if (at < text.length) out.push({ text: text.slice(at) });
  return out;
}

export function markdown(source: string): Block[] {
  const blocks: Block[] = [];
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  let para: string[] = [];
  const flush = () => {
    if (para.length) blocks.push({ type: 'p', inline: inline(para.join(' ')) });
    para = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed.startsWith('```')) {
      flush();
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith('```')) body.push(lines[i++]);
      blocks.push({ type: 'code', text: body.join('\n') });
      continue;
    }
    if (!trimmed) {
      flush();
      continue;
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(trimmed);
    if (heading) {
      flush();
      blocks.push({ type: 'h', level: heading[1].length, inline: inline(heading[2].replace(/\s*#+\s*$/, '')) });
      continue;
    }
    const bullet = /^[-*•]\s+(.*)$/.exec(trimmed);
    const numbered = /^\d{1,3}[.)]\s+(.*)$/.exec(trimmed);
    if (bullet || numbered) {
      flush();
      const type = bullet ? 'ul' : 'ol';
      const last = blocks[blocks.length - 1];
      const item = inline((bullet ?? numbered)![1]);
      if (last && last.type === type) last.items.push(item);
      else blocks.push({ type, items: [item] });
      continue;
    }
    // A line that is only bold text reads as a heading (models often write them that way).
    const strong = /^\*\*([^*]+)\*\*:?$/.exec(trimmed);
    if (strong && para.length === 0) {
      blocks.push({ type: 'h', level: 3, inline: [{ text: strong[1].replace(/:$/, '') }] });
      continue;
    }
    para.push(trimmed);
  }
  flush();
  return blocks;
}

/** Bar heights (0..1) for the small live waveform, from the louder of the two sides. */
export function levelBars(level: Pick<MeetingLevel, 'mic_db' | 'system_db'> | null, bars: number, phase: number): number[] {
  const db = level ? Math.max(level.mic_db, level.system_db) : -100;
  // -55 dB (room noise) to -12 dB (clear speech) maps to 0..1.
  const loud = Math.min(1, Math.max(0, (db + 55) / 43));
  return Array.from({ length: bars }, (_, i) => {
    const wobble = 0.55 + 0.45 * Math.sin(phase * 1.7 + i * 1.9);
    return Math.min(1, 0.16 + loud * wobble * 0.84);
  });
}

export type DayGroup<T> = { key: string; label: string; items: T[] };

/** Matches a search term anywhere in the text, for highlighting. Case-insensitive, literal. */
export function splitMatches(text: string, term: string): { text: string; hit: boolean }[] {
  const needle = term.trim();
  if (!needle) return [{ text, hit: false }];
  const out: { text: string; hit: boolean }[] = [];
  const lower = text.toLowerCase();
  const find = needle.toLowerCase();
  let at = 0;
  for (;;) {
    const i = lower.indexOf(find, at);
    if (i < 0) break;
    if (i > at) out.push({ text: text.slice(at, i), hit: false });
    out.push({ text: text.slice(i, i + find.length), hit: true });
    at = i + find.length;
  }
  if (at < text.length) out.push({ text: text.slice(at), hit: false });
  return out;
}

// Development-only mock of the Notetaker commands, used when the UI runs in a plain browser.
// Sample meetings are invented. Recording, the second pass and chat answers are simulated with
// timers so every state of the views can be inspected without the desktop app.
import type { MeetingDetail, MeetingFolder, MeetingItem, MeetingMessage, MeetingQuery, MeetingSegment, MeetingTake } from '@/lib/api';

type Note = Omit<MeetingDetail, 'recording' | 'busy' | 'has_audio' | 'audio_bytes'>;
type Line = ['me' | 'them' | 's1', string];

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const emit = (name: string, detail?: unknown) => window.dispatchEvent(new CustomEvent(name, { detail }));
const wait = <T>(value: T, ms = 90) => new Promise<T>((resolve) => setTimeout(() => resolve(value instanceof ArrayBuffer ? value : structuredClone(value)), ms));
const changed = (id: string | null) => emit('meeting://changed', { id });

const SYNC: Line[] = [
  ['me', 'Okay, let us get started. Three things today: the onboarding numbers, the export bug, and what we ship next week.'],
  ['them', 'Onboarding first. Completion went from 61 to 68 percent after we removed the workspace step.'],
  ['me', 'That is a bigger jump than I expected. Is it holding for people who sign up on mobile?'],
  ['them', 'Mostly. Mobile is at 64, desktop at 71. The drop on mobile is still the email confirmation screen.'],
  ['me', 'Then let us test the magic link there. I would rather fix that one screen than redesign the whole flow.'],
  ['them', 'Agreed. I can have a prototype by Thursday if design sends the copy tomorrow.'],
  ['me', 'I will ask Noor for the copy today. What about the export bug?'],
  ['them', 'It only happens with more than ten thousand rows. The job times out and the user sees an empty file.'],
  ['me', 'So we should move large exports to a background job and email the link.'],
  ['them', 'Yes. That is about three days of work, including the progress indicator.'],
  ['me', 'Fine. Put it ahead of the dashboard filters. Customers are asking about exports every week.'],
  ['them', 'Okay. Then next week we ship the magic link test and the export fix, and filters move to the sprint after.'],
  ['me', 'Good. One more thing: can we add a short note in the changelog about the new export emails?'],
  ['them', 'Sure, I will write it and send it to you for a quick review.'],
];
const VENDOR: Line[] = [
  ['them', 'Thanks for making time. I wanted to walk through the new pricing before your renewal in March.'],
  ['me', 'Sure. The main question on our side is what happens to the event limit.'],
  ['them', 'The growth plan now includes fifty million events a month. Above that it is billed per million.'],
  ['s1', 'And the data retention stays at thirteen months on that plan, which is what your team asked for last year.'],
  ['me', 'What does the overage cost? We had two months above forty million.'],
  ['them', 'Eighteen dollars per extra million. If you commit to two years, we can bring that down to fourteen.'],
  ['me', 'I cannot commit to two years today. Can you send both options in writing so I can share them with finance?'],
  ['them', 'Of course. I will send the comparison this afternoon, with the single sign-on add-on listed separately.'],
  ['me', 'Great. We will come back with a decision by the twentieth.'],
];
const DEBRIEF: Line[] = [
  ['me', 'Let us do a quick debrief while it is fresh. Overall impression?'],
  ['them', 'Strong portfolio, and she explained her decisions clearly. The research section was the best part.'],
  ['me', 'I agree. I was less sure about how she handles pushback from engineering.'],
  ['them', 'She gave one example, the checkout redesign, but it was a small team. We should ask her references about that.'],
  ['me', 'Good idea. Anything that worried you?'],
  ['them', 'Only the notice period. She can start in ten weeks at the earliest.'],
  ['me', 'That is workable. I would move her to the final round with the design exercise.'],
  ['them', 'Same. I will write up my notes tonight and send the exercise brief tomorrow.'],
];
const SHORT: Line[] = [
  ['me', 'Quick check on the release checklist. Is the migration script reviewed?'],
  ['them', 'Reviewed and merged this morning. Only the rollback note is missing.'],
  ['me', 'I will add the rollback note. Then we are good for Tuesday.'],
];
const LIVE: Line[] = [
  ['them', 'Can everyone see my screen? I will start with the timeline.'],
  ['me', 'Yes, we can see it. Go ahead.'],
  ['them', 'The beta opens on the fourth. We need the help articles ready two days before that.'],
  ['me', 'I can take the help articles. How many do we need?'],
  ['them', 'Six for the launch, and two more for the admin settings later in the month.'],
  ['me', 'Okay. I will draft the first three this week and share them for review on Friday.'],
  ['them', 'Perfect. The other open point is pricing on the landing page.'],
  ['me', 'Let us keep the current prices for the beta and revisit them after the first thirty days.'],
  ['them', 'Agreed. I will update the page and send the link around.'],
];

const SUMMARY_SYNC = `Onboarding completion rose from 61 to 68 percent after the workspace step was removed. Mobile still trails desktop because of the email confirmation screen, so the team will test a magic link there instead of redesigning the flow. Large exports will move to a background job.

### Decisions
- Test a magic link on the mobile email confirmation screen.
- Move exports above ten thousand rows to a background job that emails a download link.
- Ship the magic link test and the export fix next week. Dashboard filters move to the following sprint.

### Action items
- **You:** ask Noor for the confirmation screen copy today.
- **Them:** build the magic link prototype by Thursday.
- **Them:** write the changelog note about export emails and send it for review.

### Numbers mentioned
- Completion: 68 percent overall, 64 on mobile, 71 on desktop.
- Export fix: about three days of work.`;
const SUMMARY_VENDOR = `The vendor presented the new growth plan ahead of the March renewal. It includes fifty million events a month and keeps thirteen months of retention. Overage is 18 dollars per extra million, or 14 with a two-year commitment.

### Decisions
- No two-year commitment was made in the call.
- A decision is due by the twentieth.

### Action items
- **Them:** send both options in writing this afternoon, with single sign-on listed separately.
- **You:** share the comparison with finance.`;
const SUMMARY_DEBRIEF = `Both interviewers were positive. The portfolio and the research work stood out. The open question is how the candidate handles pushback from engineering, which the references should cover. She can start in ten weeks.

### Decisions
- Move the candidate to the final round with the design exercise.

### Action items
- **Them:** write up interview notes tonight and send the exercise brief tomorrow.
- **You:** ask the references about working with engineering.`;
const SUMMARY_LIVE = `The beta opens on the fourth, and six help articles are needed two days earlier. Prices stay as they are during the beta and are reviewed after thirty days.

### Action items
- **You:** draft the first three help articles this week and share them on Friday.
- **Them:** update the landing page and send the link.`;

let segmentId = 1;
function script(lines: Line[], take = 0, startMs = 4_000): MeetingSegment[] {
  let at = startMs;
  return lines.map(([speaker, text]) => {
    const length = Math.max(1_800, text.split(' ').length * 370);
    const segment: MeetingSegment = { id: segmentId++, take, channel: speaker === 'me' ? 'mic' : 'system', speaker, start_ms: at, end_ms: at + length, text, edited: false };
    at += length + 700;
    return segment;
  });
}
const endOf = (segments: MeetingSegment[]) => (segments.length ? segments[segments.length - 1].end_ms + 3_000 : 0);
const take = (idx: number, started_at: number, offset_ms: number, duration_ms: number, state: MeetingTake['audio_state'] = 'encoded'): MeetingTake => ({
  idx,
  started_at,
  offset_ms,
  duration_ms,
  audio_state: state,
  audio_bytes: state === 'encoded' ? Math.round((duration_ms / 1000) * 2 * 3_000) : 0,
  refined: state !== 'staging',
});

let noteNumber = 0;
function note(ago: number, title: string, lines: Line[], over: Partial<Note> = {}): Note {
  const created = Date.now() - ago;
  const segments = script(lines);
  const recorded = Math.max(endOf(segments), over.recorded_ms ?? 0);
  return {
    id: `10000000-0000-4000-8000-${String(++noteNumber).padStart(12, '0')}`,
    created_at: created,
    updated_at: created + recorded,
    title,
    title_source: title ? 'auto' : 'none',
    status: 'complete',
    stage: null,
    progress: null,
    failure: null,
    summary_status: 'none',
    summary: null,
    recorded_ms: recorded,
    folder_id: null,
    audio_deleted_at: null,
    notes: '',
    stt_provider: 'elevenlabs',
    stt_model: 'scribe_v2_realtime',
    language: 'en',
    speakers: { me: '', them: '' },
    takes: [take(0, created, 0, recorded)],
    segments,
    ...over,
  };
}

let folders: { id: string; name: string; created_at: number }[] = [
  { id: 'f-product', name: 'Product', created_at: Date.now() - 40 * DAY },
  { id: 'f-hiring', name: 'Hiring', created_at: Date.now() - 30 * DAY },
  { id: 'f-clients', name: 'Clients', created_at: Date.now() - 20 * DAY },
];

function seed(): Note[] {
  const long = note(1.2 * HOUR, 'Weekly product sync', [...SYNC, ...LIVE, ...SYNC.slice(2, 10)], {
    folder_id: 'f-product',
    summary: SUMMARY_SYNC,
    summary_status: 'ready',
    notes: 'Ask about mobile numbers.\nExport bug: who owns it?',
  });
  const vendor = note(4 * HOUR, 'Vendor call: analytics pricing', VENDOR, {
    folder_id: 'f-clients',
    summary: SUMMARY_VENDOR,
    summary_status: 'ready',
    speakers: { me: '', them: 'Priya', s1: 'Jonas' },
  });
  const debrief = note(DAY + 2 * HOUR, 'Design lead interview debrief', DEBRIEF.slice(0, 5), { folder_id: 'f-hiring', summary: SUMMARY_DEBRIEF, summary_status: 'ready' });
  // A second take, recorded after a pause.
  const firstEnd = debrief.recorded_ms;
  const more = script(DEBRIEF.slice(5), 1, firstEnd + 2_000);
  debrief.segments.push(...more);
  debrief.recorded_ms = endOf(more);
  debrief.takes = [take(0, debrief.created_at, 0, firstEnd), take(1, debrief.created_at + 9 * MIN, firstEnd, debrief.recorded_ms - firstEnd)];

  const short = note(DAY + 6 * HOUR, 'Release checklist check-in', SHORT, { summary_status: 'skipped', title_source: 'user' });
  const failed = note(3 * DAY, 'Roadmap planning for the first quarter', SYNC.slice(0, 9), {
    folder_id: 'f-product',
    summary_status: 'failed',
    failure: 'The transcript could not be improved: the speech provider refused the request. The live transcript is kept.',
  });
  failed.takes[0].refined = false;
  const noAudio = note(5 * DAY, 'Quarterly business review with the regional partners team, including budget follow-ups and open risks', VENDOR.slice(0, 7), {
    folder_id: 'f-clients',
    summary: SUMMARY_VENDOR,
    summary_status: 'ready',
    audio_deleted_at: Date.now() - 2 * DAY,
  });
  noAudio.takes = [take(0, noAudio.created_at, 0, noAudio.recorded_ms, 'deleted')];
  const accidental = note(9 * DAY, '', [], { recorded_ms: 12_000, summary_status: 'skipped' });
  const processing = note(12 * DAY, 'Support handoff with Dana', DEBRIEF.slice(0, 6), { status: 'processing', stage: 'transcribing', progress: 0.42 });
  processing.takes[0].refined = false;
  return [long, vendor, debrief, short, failed, noAudio, accidental, processing];
}

// Preview switches: `?mock=empty` starts with no notes or folders, `?mock=nomic` makes Start fail.
const MOCK = new URLSearchParams(window.location.search).get('mock') ?? '';
if (MOCK === 'empty') folders = [];
let notes: Note[] = MOCK === 'empty' ? [] : seed();
const busy = new Set<string>(notes.filter((n) => n.status === 'processing').map((n) => n.id));
const threads = new Map<string, MeetingMessage[]>();
let messageId = 1;
const streams = new Map<string, { timer: number; message: MeetingMessage }>();

// The simulated recording.
let live: { id: string; take: number; offset: number; startedAt: number; level: number; text: number; draft: number; line: number; lineStart: number; who: 'me' | 'them' } | null = null;
// The Notepad preview (`#/notepad`) shows this note.
let notepadTarget: string | null = null;

const hasAudio = (n: Note) => n.takes.some((t) => t.audio_state === 'encoded' || t.audio_state === 'staging');
const audioBytes = (n: Note) => n.takes.reduce((sum, t) => sum + t.audio_bytes, 0);
const plain = (markdown: string) =>
  markdown
    .split('\n')[0]
    .replace(/[*_`#]/g, '')
    .trim();

function item(n: Note): MeetingItem {
  return {
    id: n.id,
    created_at: n.created_at,
    updated_at: n.updated_at,
    title: n.title,
    status: n.status,
    stage: n.stage,
    progress: n.progress,
    failure: n.failure,
    summary_status: n.summary_status,
    recorded_ms: n.recorded_ms,
    folder_id: n.folder_id,
    preview: n.summary ? plain(n.summary).slice(0, 420) : null,
    has_audio: hasAudio(n),
    audio_deleted_at: n.audio_deleted_at,
    segments: n.segments.length,
  };
}
function detail(n: Note): MeetingDetail {
  return { ...n, recording: live?.id === n.id, busy: busy.has(n.id), has_audio: hasAudio(n), audio_bytes: audioBytes(n) };
}
function find(id: unknown): Note {
  const n = notes.find((x) => x.id === id);
  if (!n) throw new Error('This note no longer exists.');
  return n;
}
function editable(n: Note) {
  if (live?.id === n.id) throw new Error('Stop the recording before changing the transcript.');
  if (busy.has(n.id)) throw new Error('Wait until the transcript is ready.');
}
function touch(n: Note) {
  n.updated_at = Date.now();
  changed(n.id);
}
const elapsed = () => (live ? live.offset + (Date.now() - live.startedAt) : 0);

function list(q: MeetingQuery): MeetingItem[] {
  const needle = q.search?.trim().toLowerCase();
  return notes
    .filter((n) => !q.folder_id || n.folder_id === q.folder_id)
    .filter((n) => !needle || [n.title, n.notes, n.summary ?? '', ...n.segments.map((s) => s.text)].some((t) => t.toLowerCase().includes(needle)))
    .sort((a, b) => b.created_at - a.created_at)
    .slice(0, q.limit ?? 100)
    .map(item);
}

function record(n: Note, takeIndex: number, offset: number) {
  const started = Date.now();
  n.status = 'recording';
  n.stage = null;
  n.progress = null;
  n.failure = null;
  n.takes.push(take(takeIndex, started, offset, 0, 'staging'));
  const state = { id: n.id, take: takeIndex, offset, startedAt: started, level: 0, text: 0, draft: 0, line: 0, lineStart: offset, who: 'them' as 'me' | 'them' };
  state.level = window.setInterval(() => {
    const t = Date.now() / 1000;
    const speaking = Math.sin(t * 0.9) > -0.55;
    const loud = -24 + 8 * Math.sin(t * 7.3) + 5 * Math.sin(t * 2.1);
    emit('meeting://level', {
      meeting_id: n.id,
      mic_db: speaking && state.who === 'me' ? loud : -62,
      system_db: speaking && state.who === 'them' ? loud : -66,
      mic_speaking: speaking && state.who === 'me',
      system_speaking: speaking && state.who === 'them',
      elapsed_ms: elapsed(),
      pending: 0,
    });
  }, 80);
  state.text = window.setInterval(() => {
    const [speaker, text] = LIVE[state.line % LIVE.length];
    state.line++;
    state.who = speaker === 'me' ? 'me' : 'them';
    const end = elapsed();
    const segment: MeetingSegment = { id: segmentId++, take: takeIndex, channel: speaker === 'me' ? 'mic' : 'system', speaker, start_ms: Math.max(offset, end - 2_600), end_ms: end, text, edited: false };
    n.segments.push(segment);
    emit('meeting://segment', { meeting_id: n.id, segment });
    state.lineStart = end;
  }, 2_800);
  // Words show up while a line is being said; the finished line then takes their place.
  state.draft = window.setInterval(() => {
    const [speaker, text] = LIVE[state.line % LIVE.length];
    const words = text.split(' ');
    const said = Math.floor(((elapsed() - state.lineStart) / 2_600) * words.length);
    if (said < 1) return;
    emit('meeting://interim', { meeting_id: n.id, take: takeIndex, channel: speaker === 'me' ? 'mic' : 'system', key: state.lineStart, text: words.slice(0, said).join(' ') });
  }, 200);
  live = state;
  notepadTarget = n.id;
}

function halt(): Note | null {
  if (!live) return null;
  const n = notes.find((x) => x.id === live!.id) ?? null;
  window.clearInterval(live.level);
  window.clearInterval(live.text);
  window.clearInterval(live.draft);
  if (n) {
    const total = elapsed();
    const current = n.takes[n.takes.length - 1];
    current.duration_ms = total - live.offset;
    current.audio_state = 'encoded';
    current.audio_bytes = Math.round((current.duration_ms / 1000) * 6_000);
    n.recorded_ms = total;
  }
  live = null;
  return n;
}

/** Walks a note through the stages of the job that runs after Stop. */
const jobRuns = new Map<string, number>();
/** Stops a note's running job, as recording more into it does. */
function cancelJob(n: Note) {
  jobRuns.set(n.id, (jobRuns.get(n.id) ?? 0) + 1);
  busy.delete(n.id);
  n.stage = null;
  n.progress = null;
  if (n.summary_status === 'pending') n.summary_status = n.summary ? 'ready' : 'none';
}
function finish(n: Note, steps: ('saving' | 'transcribing' | 'summarizing')[]) {
  const run = (jobRuns.get(n.id) ?? 0) + 1;
  jobRuns.set(n.id, run);
  const stale = () => jobRuns.get(n.id) !== run;
  busy.add(n.id);
  n.status = 'processing';
  n.failure = null;
  const queue = [...steps];
  const next = () => {
    if (stale()) return;
    if (!notes.includes(n)) return void busy.delete(n.id);
    const stage = queue.shift();
    if (!stage) {
      n.status = 'complete';
      n.stage = null;
      n.progress = null;
      busy.delete(n.id);
      return touch(n), changed(null);
    }
    n.stage = stage;
    n.progress = null;
    if (stage === 'summarizing') n.summary_status = 'pending';
    touch(n);
    if (stage === 'transcribing') {
      let done = 0;
      const tick = window.setInterval(() => {
        if (stale()) return window.clearInterval(tick);
        done++;
        n.progress = done / 6;
        touch(n);
        if (done < 6) return;
        window.clearInterval(tick);
        n.takes.forEach((t) => (t.refined = true));
        next();
      }, 380);
      return;
    }
    window.setTimeout(
      () => {
        if (stale()) return;
        if (stage === 'summarizing') {
          const said = n.segments.reduce((sum, s) => sum + s.text.length, 0) + n.notes.length;
          if (said < 120) n.summary_status = 'skipped';
          else {
            n.summary = n.segments.some((s) => s.text.includes('beta')) ? SUMMARY_LIVE : SUMMARY_SYNC;
            n.summary_status = 'ready';
            if (n.title_source === 'none') {
              n.title = n.summary === SUMMARY_LIVE ? 'Beta launch: help articles and pricing' : 'Onboarding numbers and the export fix';
              n.title_source = 'auto';
            }
          }
        }
        next();
      },
      stage === 'saving' ? 700 : 1_800,
    );
  };
  next();
}

function answer(question: string, n: Note | null): string {
  const q = question.toLowerCase();
  if (q.includes('email'))
    return `Here is a follow-up you can send:\n\n**Subject:** Next steps from today\n\nHi all,\n\nThanks for the call. To confirm what we agreed:\n\n- The magic link test and the export fix ship next week.\n- Dashboard filters move to the following sprint.\n- I will send the confirmation screen copy today.\n\nPlease reply if I missed anything.\n\nBest,\nYou`;
  if (q.includes('action'))
    return `These action items were mentioned:\n\n1. **You:** ask Noor for the confirmation screen copy today.\n2. **Them:** build the magic link prototype by Thursday.\n3. **Them:** write the changelog note about export emails.\n\nNo owner was named for the dashboard filters.`;
  if (q.includes('blind'))
    return `A few things were not discussed:\n\n- **Rollback:** nobody said what happens if the magic link test lowers completion.\n- **Support:** large exports by email will raise questions, and no help article was planned.\n- **Capacity:** three days for the export fix assumes nobody is pulled onto incidents.`;
  if (q.includes('miss') || q.includes('so far'))
    return `So far: the beta opens on the fourth and needs six help articles two days earlier. You offered to draft the first three this week. Pricing on the landing page stays as it is for the beta.`;
  if (!n) return `Across your recent notes, three threads are still open:\n\n- **Analytics renewal:** a decision is due by the twentieth.\n- **Design lead hire:** the candidate moves to the final round, references pending.\n- **Exports:** the background job ships next week.\n\nAsk about any of them for details.`;
  return `In “${n.title || 'this note'}”, the closest match to your question is this: the team agreed on the next steps and named an owner for each. The transcript does not say more than that, so treat anything beyond it as open.`;
}

function ask(meetingId: string | null, question: string): MeetingMessage[] {
  const thread = meetingId ?? 'all';
  if (streams.has(thread)) throw new Error('Wait for the current answer, or stop it first.');
  const n = meetingId ? find(meetingId) : null;
  const rows = threads.get(thread) ?? [];
  threads.set(thread, rows);
  const user: MeetingMessage = { id: messageId++, meeting_id: meetingId, role: 'user', content: question, status: 'ok', model: null, created_at: Date.now() };
  const reply: MeetingMessage = { id: messageId++, meeting_id: meetingId, role: 'assistant', content: '', status: 'streaming', model: 'preview-model', created_at: Date.now() };
  rows.push(user, reply);
  if (/\bfail\b/i.test(question)) {
    window.setTimeout(() => {
      reply.status = 'failed';
      reply.content = 'The chat model did not answer: the request timed out.';
      emit('meeting://chat', { thread, id: reply.id, done: { ...reply } });
    }, 900);
    return [{ ...user }, { ...reply }];
  }
  const words = answer(question, n).split(/(?<=\s)/);
  let at = 0;
  const timer = window.setInterval(() => {
    const delta = words.slice(at, at + 3).join('');
    at += 3;
    reply.content += delta;
    emit('meeting://chat', { thread, id: reply.id, delta });
    if (at < words.length) return;
    window.clearInterval(timer);
    streams.delete(thread);
    reply.status = 'ok';
    emit('meeting://chat', { thread, id: reply.id, done: { ...reply } });
  }, 45);
  // The first words take a moment, as with a real model.
  streams.set(thread, { timer, message: reply });
  return [{ ...user }, { ...reply }];
}

/** A soft tone while someone speaks and silence between, so the player has something to play. */
function audio(n: Note, startMs: number, lenMs: number): ArrayBuffer {
  if (!hasAudio(n)) throw new Error('The recording of this note was deleted.');
  const length = Math.max(0, Math.min(lenMs, 60_000, n.recorded_ms - startMs));
  const pcm = new Int16Array(Math.floor(length * 16));
  for (const s of n.segments) {
    if (s.end_ms <= startMs || s.start_ms >= startMs + length) continue;
    const pitch = s.speaker === 'me' ? 185 : 250;
    const from = Math.max(0, Math.floor((s.start_ms - startMs) * 16));
    const to = Math.min(pcm.length, Math.floor((s.end_ms - startMs) * 16));
    for (let i = from; i < to; i++) {
      const t = i / 16_000;
      const syllable = 0.55 + 0.45 * Math.sin(t * 2 * Math.PI * 3.1);
      pcm[i] = Math.round(Math.sin(t * 2 * Math.PI * pitch) * syllable * 5_500);
    }
  }
  return pcm.buffer;
}

function markdownOf(n: Note): string {
  const name = (key: string) => n.speakers[key]?.trim() || (key === 'me' ? 'You' : key === 'them' ? 'Them' : 'Speaker');
  return [`# ${n.title || 'Untitled note'}`, n.summary ? `## Summary\n\n${n.summary}` : '', n.notes.trim() ? `## My notes\n\n${n.notes.trim()}` : '', n.segments.length ? `## Transcript\n\n${n.segments.map((s) => `**${name(s.speaker)}:** ${s.text}`).join('\n\n')}` : '']
    .filter(Boolean)
    .join('\n\n');
}

/** Starts a simulated recording in a new note, as Start Notetaker does. */
function begin(): string {
  if (live) throw new Error('A meeting is already being recorded.');
  if (MOCK === 'nomic') throw new Error('No microphone was found. Connect one, or pick another in Audio settings.');
  const n = note(0, '', []);
  n.takes = [];
  n.recorded_ms = 0;
  notes.unshift(n);
  record(n, 0, 0);
  changed(null);
  // The app shows the new note in the Notepad window.
  emit('meeting://open', { id: n.id, window: 'notepad' });
  return n.id;
}

// The pill only exists while recording, so its preview (`#/meetingpill`) starts one. `?live=1`
// does the same for any other view, for example `#/notepad?live=1`.
if (window.location.hash.includes('meetingpill') || /[?&]live=1/.test(window.location.hash)) begin();

/** Handles a Notetaker command, or returns `undefined` when the command is not one. */
export function mockNotetaker(cmd: string, args: Record<string, unknown>): Promise<unknown> | undefined {
  switch (cmd) {
    case 'meetings_list':
      return wait(list((args.query ?? {}) as MeetingQuery));
    case 'meeting_get':
      return wait(detail(find(args.id)));
    case 'meeting_live':
      return wait(live ? { meeting_id: live.id, take: live.take, offset_ms: live.offset, started_at: live.startedAt, live_text: true, notice: null } : null, 30);
    case 'meeting_permissions': {
      // `?access=denied` in the hash shows the refused state.
      const refused = /[?&]access=denied/.test(window.location.hash);
      return wait({
        microphone: 'allowed',
        system_audio: refused ? 'denied' : 'unknown',
        microphone_path: 'System Settings > Privacy & Security > Microphone',
        system_audio_path: 'System Settings > Privacy & Security > Screen & System Audio Recording > System Audio Recording Only',
      });
    }
    case 'meeting_fix_permission':
      return wait(undefined);
    case 'meeting_start':
      return wait(begin(), 200);
    case 'meeting_resume': {
      if (live) throw new Error('A meeting is already being recorded.');
      const n = find(args.id);
      // Recording more stops the job that was writing the note up; Stop starts it again.
      cancelJob(n);
      record(n, n.takes.length, n.recorded_ms);
      touch(n);
      changed(null);
      return wait(n.id, 200);
    }
    case 'meeting_stop': {
      const n = halt();
      if (!n) return wait(null);
      finish(n, ['saving', 'transcribing', 'summarizing']);
      changed(null);
      return wait(n.id, 150);
    }
    case 'meeting_update': {
      const n = find(args.id);
      const patch = args.patch as { title?: string; notes?: string; folder_id?: string | null };
      if (patch.title !== undefined) {
        n.title = patch.title.trim();
        n.title_source = n.title ? 'user' : 'none';
      }
      if (patch.notes !== undefined) n.notes = patch.notes;
      if (patch.folder_id !== undefined) n.folder_id = patch.folder_id;
      touch(n);
      if (patch.folder_id !== undefined || patch.title !== undefined) changed(null);
      return wait(undefined);
    }
    case 'meeting_delete': {
      const n = find(args.id);
      if (args.audioOnly) {
        if (live?.id === n.id) throw new Error('Stop the recording first.');
        n.takes.forEach((t) => {
          t.audio_state = 'deleted';
          t.audio_bytes = 0;
        });
        n.audio_deleted_at = Date.now();
        touch(n);
        return wait(undefined);
      }
      if (live?.id === n.id) halt();
      const stream = streams.get(n.id);
      if (stream) window.clearInterval(stream.timer);
      streams.delete(n.id);
      threads.delete(n.id);
      busy.delete(n.id);
      notes = notes.filter((x) => x !== n);
      if (notepadTarget === n.id) notepadTarget = null;
      changed(n.id);
      changed(null);
      return wait(undefined);
    }
    case 'meeting_rename_speaker': {
      const n = find(args.id);
      n.speakers[String(args.speaker)] = String(args.name).trim();
      touch(n);
      return wait(undefined);
    }
    case 'meeting_add_speaker': {
      const n = find(args.id);
      let index = 1;
      while (`s${index}` in n.speakers) index++;
      n.speakers[`s${index}`] = String(args.name).trim();
      touch(n);
      return wait(`s${index}`);
    }
    case 'meeting_remove_speaker': {
      const n = find(args.id);
      const key = String(args.speaker);
      if (key === 'me' || key === 'them') throw new Error('This speaker cannot be removed.');
      n.segments.forEach((s) => {
        if (s.speaker === key) s.speaker = s.channel === 'mic' ? 'me' : 'them';
      });
      delete n.speakers[key];
      touch(n);
      return wait(undefined);
    }
    case 'meeting_segments_edit': {
      const ids = args.ids as number[];
      const n = notes.find((x) => x.segments.some((s) => s.id === ids[0]));
      if (!n) throw new Error('This part of the transcript no longer exists.');
      editable(n);
      const picked = n.segments.filter((s) => ids.includes(s.id));
      const first = picked[0];
      first.text = String(args.text).trim();
      first.end_ms = Math.max(...picked.map((s) => s.end_ms));
      first.edited = true;
      n.segments = n.segments.filter((s) => s === first || !ids.includes(s.id));
      touch(n);
      return wait(undefined);
    }
    case 'meeting_segments_speaker': {
      const ids = args.ids as number[];
      const n = notes.find((x) => x.segments.some((s) => s.id === ids[0]));
      if (!n) throw new Error('This part of the transcript no longer exists.');
      editable(n);
      n.segments.forEach((s) => {
        if (ids.includes(s.id)) s.speaker = String(args.speaker);
      });
      touch(n);
      return wait(undefined);
    }
    case 'meeting_segments_delete': {
      const ids = args.ids as number[];
      const n = notes.find((x) => x.segments.some((s) => s.id === ids[0]));
      if (!n) throw new Error('This part of the transcript no longer exists.');
      editable(n);
      n.segments = n.segments.filter((s) => !ids.includes(s.id));
      touch(n);
      return wait(undefined);
    }
    case 'meeting_audio':
      return wait(audio(find(args.id), Number(args.startMs), Number(args.lenMs)), 160);
    case 'meeting_summarize': {
      const n = find(args.id);
      if (live?.id === n.id) throw new Error('Stop the recording first.');
      if (busy.has(n.id)) throw new Error('This note is already being worked on.');
      finish(n, ['summarizing']);
      return wait(undefined);
    }
    case 'meeting_retranscribe': {
      const n = find(args.id);
      if (busy.has(n.id)) throw new Error('This note is already being worked on.');
      if (!hasAudio(n)) throw new Error('The recording of this note was deleted.');
      finish(n, ['transcribing', 'summarizing']);
      return wait(undefined);
    }
    case 'meeting_ask':
      return wait(ask((args.meetingId as string | null) ?? null, String(args.question)), 250);
    case 'meeting_messages':
      return wait(threads.get((args.meetingId as string | null) ?? 'all') ?? []);
    case 'meeting_chat_stop': {
      const thread = (args.meetingId as string | null) ?? 'all';
      const stream = streams.get(thread);
      if (!stream) return wait(false);
      window.clearInterval(stream.timer);
      streams.delete(thread);
      stream.message.status = 'stopped';
      emit('meeting://chat', { thread, id: stream.message.id, done: { ...stream.message } });
      return wait(true);
    }
    case 'meeting_chat_clear': {
      const thread = (args.meetingId as string | null) ?? 'all';
      const stream = streams.get(thread);
      if (stream) window.clearInterval(stream.timer);
      streams.delete(thread);
      threads.delete(thread);
      return wait(undefined);
    }
    case 'meeting_copy': {
      const kind = String(args.kind);
      let text = '';
      if (kind === 'message') {
        const rows = threads.get((args.id as string | null) ?? 'all') ?? [];
        text = rows.find((m) => m.id === args.messageId)?.content ?? '';
      } else {
        const n = find(args.id);
        text = kind === 'summary' ? (n.summary ?? '') : kind === 'notes' ? n.notes : kind === 'transcript' ? n.segments.map((s) => s.text).join('\n') : markdownOf(n);
      }
      if (!text.trim()) throw new Error('There is nothing to copy yet.');
      void navigator.clipboard?.writeText(text).catch(() => {});
      return wait(undefined);
    }
    case 'meeting_folders': {
      const rows: MeetingFolder[] = folders.map((f) => ({ ...f, notes: notes.filter((n) => n.folder_id === f.id).length })).sort((a, b) => a.name.localeCompare(b.name));
      return wait(rows);
    }
    case 'meeting_folder_create': {
      const name = String(args.name).trim();
      if (!name) throw new Error('Give the folder a name.');
      if (folders.some((f) => f.name.toLowerCase() === name.toLowerCase())) throw new Error('A folder with that name already exists.');
      const id = `f-${crypto.randomUUID().slice(0, 8)}`;
      folders.push({ id, name, created_at: Date.now() });
      changed(null);
      return wait(id);
    }
    case 'meeting_folder_rename': {
      const name = String(args.name).trim();
      if (!name) throw new Error('Give the folder a name.');
      if (folders.some((f) => f.id !== args.id && f.name.toLowerCase() === name.toLowerCase())) throw new Error('A folder with that name already exists.');
      const folder = folders.find((f) => f.id === args.id);
      if (folder) folder.name = name;
      changed(null);
      return wait(undefined);
    }
    case 'meeting_folder_delete': {
      folders = folders.filter((f) => f.id !== args.id);
      notes.forEach((n) => {
        if (n.folder_id === args.id) n.folder_id = null;
      });
      changed(null);
      return wait(undefined);
    }
    case 'meeting_storage':
      return wait({ audio_bytes: notes.reduce((sum, n) => sum + audioBytes(n), 0) });
    case 'notepad_open':
      if (args.id) notepadTarget = String(args.id);
      emit('meeting://open', { id: notepadTarget, window: 'notepad' });
      return wait(undefined);
    case 'notepad_target': {
      // `#/notepad?note=<n>` picks a sample note by its position in the list; `none` shows the empty window.
      const pick = new URLSearchParams(window.location.hash.split('?')[1] ?? '').get('note');
      if (pick === 'none') return wait(null);
      const sorted = [...notes].sort((a, b) => b.created_at - a.created_at);
      return wait(notepadTarget ?? live?.id ?? sorted[Number(pick) || 0]?.id ?? null);
    }
    case 'notepad_close':
      return wait(undefined);
    case 'notetaker_open_main':
      if (!args.settings) emit('meeting://open', { id: args.id ?? null, window: 'main' });
      return wait(undefined);
    default:
      return undefined;
  }
}

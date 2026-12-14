import { describe, expect, it } from 'vitest';
import type { MeetingDetail, MeetingInterim, MeetingSegment } from '@/lib/api';
import { durationLabel, inline, levelBars, looksAccidental, markdown, paragraphs, pauseMarks, readMinutes, speakerList, speakerTone, placeSegment, splitMatches, stageLabel, timer, withDrafts } from './model';

const seg = (id: number, speaker: string, start: number, text: string, over: Partial<MeetingSegment> = {}): MeetingSegment => ({
  id,
  take: 0,
  channel: speaker === 'me' ? 'mic' : 'system',
  speaker,
  start_ms: start,
  end_ms: start + 1_000,
  text,
  edited: false,
  ...over,
});

describe('paragraphs', () => {
  const speakers = { me: 'You', them: 'Rahim', s1: 'Nadia' };

  it('joins a speaker’s consecutive lines and keeps the segment ids', () => {
    const out = paragraphs([seg(1, 'me', 0, 'Hello.'), seg(2, 'me', 2_000, ' How are you? '), seg(3, 'them', 4_000, 'Fine.'), seg(4, 'me', 6_000, 'Good.')], speakers);
    expect(out.map((p) => [p.name, p.text, p.ids])).toEqual([
      ['You', 'Hello. How are you?', [1, 2]],
      ['Rahim', 'Fine.', [3]],
      ['You', 'Good.', [4]],
    ]);
    expect(out[0].endMs).toBe(3_000);
  });

  it('starts a new paragraph after a long gap, a new take, or a long run', () => {
    expect(paragraphs([seg(1, 'me', 0, 'One.'), seg(2, 'me', 40_000, 'Two.')], speakers)).toHaveLength(2);
    expect(paragraphs([seg(1, 'me', 0, 'One.'), seg(2, 'me', 2_000, 'Two.', { take: 1 })], speakers)).toHaveLength(2);
    const long = 'word '.repeat(190);
    expect(paragraphs([seg(1, 'me', 0, long), seg(2, 'me', 2_000, 'More.'), seg(3, 'me', 4_000, 'Last.')], speakers).map((p) => p.ids)).toEqual([[1], [2, 3]]);
  });

  it('skips empty lines and marks edited paragraphs', () => {
    const out = paragraphs([seg(1, 'me', 0, '  '), seg(2, 'me', 1_000, 'Kept.'), seg(3, 'me', 2_000, 'Fixed.', { edited: true })], speakers);
    expect(out).toHaveLength(1);
    expect(out[0].edited).toBe(true);
    expect(out[0].key).toBe('p2');
  });

  it('places a live line by its time, like a reload would', () => {
    const list = [seg(1, 'them', 0, 'A'), seg(3, 'them', 5_000, 'C')];
    expect(placeSegment(list, seg(4, 'me', 6_000, 'D')).map((s) => s.id)).toEqual([1, 3, 4]);
    expect(placeSegment(list, seg(2, 'me', 2_000, 'B')).map((s) => s.id)).toEqual([1, 2, 3]);
    expect(placeSegment(list, seg(5, 'me', 5_000, 'same start')).map((s) => s.id)).toEqual([1, 3, 5]);
    expect(placeSegment(list, seg(2, 'me', 5_000, 'same start, older id')).map((s) => s.id)).toEqual([1, 2, 3]);
    expect(placeSegment(list, seg(3, 'them', 5_000, 'again'))).toBe(list);
    expect(placeSegment([], seg(1, 'me', 0, 'first'))).toHaveLength(1);
  });

  it('shows words in progress where they will land, without touching the finished paragraphs', () => {
    const draft = (channel: 'mic' | 'system', key: number, text: string, take = 0): MeetingInterim => ({ meeting_id: 'n', take, channel, key, text });
    const settled = paragraphs([seg(1, 'them', 0, 'Hello.'), seg(2, 'me', 2_000, 'Hi there.')], speakers);
    expect(withDrafts(settled, [], speakers)).toBe(settled);
    expect(withDrafts(settled, [draft('mic', 3_000, '  ')], speakers)).toEqual(settled);

    // The same speaker keeps talking: the words follow their last paragraph.
    const mine = withDrafts(settled, [draft('mic', 2_500, ' how are ')], speakers);
    expect(mine).toHaveLength(2);
    expect(mine[1]).toMatchObject({ key: 'p2', text: 'Hi there.', draft: 'how are' });
    expect(mine[0]).toBe(settled[0]);
    expect(settled[1].draft).toBeUndefined();

    // The other side starts: a new paragraph that holds only the words in progress.
    const theirs = withDrafts(settled, [draft('system', 3_200, 'so the plan')], speakers);
    expect(theirs).toHaveLength(3);
    expect(theirs[2]).toMatchObject({ key: 'draft-system', speaker: 'them', name: 'Rahim', text: '', draft: 'so the plan', ids: [], startMs: 3_200 });

    // Both at once: in the order they began. A new take or a long silence starts a new paragraph.
    const both = withDrafts(settled, [draft('system', 3_200, 'so'), draft('mic', 3_000, 'and')], speakers);
    expect(both.map((p) => [p.speaker, p.draft])).toEqual([['them', undefined], ['me', 'and'], ['them', 'so']]);
    expect(withDrafts(settled, [draft('mic', 3_000, 'later', 1)], speakers)).toHaveLength(3);
    expect(withDrafts(settled, [draft('mic', 40_000, 'much later')], speakers)).toHaveLength(3);
  });

  it('names and colours speakers', () => {
    expect(speakerList({ s10: 'Zed', them: 'Them', s2: 'Amy', me: 'You' }).map((s) => s.key)).toEqual(['me', 'them', 's2', 's10']);
    expect(speakerTone('me', speakers)).toBe('rgb(var(--you))');
    expect(speakerTone('them', speakers)).toBe('rgb(var(--ink))');
    expect(speakerTone('s1', speakers)).toBe('rgb(var(--sp-0))');
    expect(paragraphs([seg(1, 'gone', 0, 'Hi.')], speakers)[0].name).toBe('Speaker');
  });
});

describe('labels', () => {
  it('keeps the timer in minutes past the hour', () => {
    expect(timer(0)).toBe('0:00');
    expect(timer(59_999)).toBe('0:59');
    expect(timer(68 * 60_000 + 18_000)).toBe('68:18');
    expect(timer(-5)).toBe('0:00');
  });

  it('rounds durations to minutes', () => {
    expect(durationLabel(20_000)).toBe('under a minute');
    expect(durationLabel(42 * 60_000)).toBe('42 min');
    expect(durationLabel(60 * 60_000)).toBe('1 h');
    expect(durationLabel(65 * 60_000 + 10_000)).toBe('1 h 5 min');
  });

  it('describes the background job', () => {
    expect(stageLabel({ status: 'recording', stage: null, progress: null })).toBe('Recording');
    expect(stageLabel({ status: 'processing', stage: 'transcribing', progress: 0.416 })).toBe('Improving the transcript 42%');
    expect(stageLabel({ status: 'processing', stage: 'saving', progress: null })).toBe('Saving the recording');
    expect(stageLabel({ status: 'processing', stage: null, progress: null })).toBe('Finishing up');
    expect(stageLabel({ status: 'complete', stage: 'summarizing', progress: null })).toBe('Writing the summary');
    expect(stageLabel({ status: 'complete', stage: null, progress: null })).toBeNull();
  });

  it('spots accidental recordings and pauses', () => {
    const note = { recording: false, recorded_ms: 6_000, notes: '', title_source: 'none', segments: [seg(1, 'me', 0, 'Testing.')] } as unknown as MeetingDetail;
    expect(looksAccidental(note)).toBe(true);
    expect(looksAccidental({ ...note, notes: 'agenda' })).toBe(false);
    expect(looksAccidental({ ...note, recorded_ms: 90_000 })).toBe(false);
    expect(looksAccidental({ ...note, recording: true })).toBe(false);
    expect(pauseMarks([{ idx: 0, offset_ms: 0 }, { idx: 1, offset_ms: 61_000 }, { idx: 2, offset_ms: 90_000 }] as never)).toEqual([61_000, 90_000]);
    expect(readMinutes('word '.repeat(700))).toBe(3);
    expect(readMinutes('short')).toBe(1);
  });
});

describe('markdown', () => {
  it('reads a summary: lead, headings and bullets', () => {
    expect(markdown('We agreed to ship.\n\n### Decisions\n- Ship on **Friday**\n- Tell the team\n')).toEqual([
      { type: 'p', inline: [{ text: 'We agreed to ship.' }] },
      { type: 'h', level: 3, inline: [{ text: 'Decisions' }] },
      { type: 'ul', items: [[{ text: 'Ship on ' }, { text: 'Friday', bold: true }], [{ text: 'Tell the team' }]] },
    ]);
  });

  it('handles numbered lists, code and bold-only headings', () => {
    const blocks = markdown('**Next steps:**\n1. First\n2) Second\n\n```\nlet a = 1;\n*not italic*\n```\ntail line\nwraps');
    expect(blocks.map((b) => b.type)).toEqual(['h', 'ol', 'code', 'p']);
    expect(blocks[0]).toEqual({ type: 'h', level: 3, inline: [{ text: 'Next steps' }] });
    expect(blocks[2]).toEqual({ type: 'code', text: 'let a = 1;\n*not italic*' });
    expect(blocks[3]).toEqual({ type: 'p', inline: [{ text: 'tail line wraps' }] });
  });

  it('parses inline marks without touching plain symbols', () => {
    expect(inline('a `b*c` **d** *e* f_g_h 2 * 3 * 4')).toEqual([
      { text: 'a ' },
      { text: 'b*c', code: true },
      { text: ' ' },
      { text: 'd', bold: true },
      { text: ' ' },
      { text: 'e', italic: true },
      { text: ' f_g_h 2 * 3 * 4' },
    ]);
    expect(inline('')).toEqual([]);
  });
});

describe('small helpers', () => {
  it('finds every literal match', () => {
    expect(splitMatches('Budget and budget.', 'BUDGET')).toEqual([
      { text: 'Budget', hit: true },
      { text: ' and ', hit: false },
      { text: 'budget', hit: true },
      { text: '.', hit: false },
    ]);
    expect(splitMatches('a.b', '.')).toEqual([{ text: 'a', hit: false }, { text: '.', hit: true }, { text: 'b', hit: false }]);
    expect(splitMatches('plain', '  ')).toEqual([{ text: 'plain', hit: false }]);
  });

  it('keeps waveform bars within range and quiet when silent', () => {
    const quiet = levelBars(null, 5, 0);
    expect(quiet.every((b) => b === 0.16)).toBe(true);
    const loud = levelBars({ mic_db: -12, system_db: -70 }, 5, 1.3);
    expect(loud.every((b) => b >= 0.16 && b <= 1)).toBe(true);
    expect(Math.max(...loud)).toBeGreaterThan(0.5);
  });
});

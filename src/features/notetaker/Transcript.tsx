import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Slider } from 'radix-ui';
import { toast } from 'sonner';
import { ArrowDown, Check, ChevronDown, ChevronUp, Clock, Copy, MoreHorizontal, Pause, PencilLine, Play, Plus, Search, Trash2, X } from 'lucide-react';
import { api, errorMessage, type MeetingDetail, type MeetingInterim } from '@/lib/api';
import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Spinner } from '@/components/ui/misc';
import { Tooltip } from '@/components/ui/tooltip';
import { fullDate } from '@/features/history/format';
import { useSettings } from '@/features/settings/settings-context';
import { cn } from '@/lib/utils';
import { useLevel, useLive } from './live';
import { paragraphs, pauseMarks, SPEAKER_ME, speakerList, speakerTone, splitMatches, timer, withDrafts, type Paragraph } from './model';
import { IconButton, LiveTimer } from './parts';
import type { MeetingPlayer } from './player';

const HINT_KEY = 'dictation-hud.notetaker.second-pass-hint';

function useDismissed(key: string) {
  const [dismissed, setDismissed] = useState(() => {
    try {
      return localStorage.getItem(key) === '1';
    } catch {
      return false;
    }
  });
  const dismiss = useCallback(() => {
    setDismissed(true);
    try {
      localStorage.setItem(key, '1');
    } catch {
      // Storage can be unavailable; the hint stays closed for this view.
    }
  }, [key]);
  return [dismissed, dismiss] as const;
}

/** Three quiet dots at the end of the live transcript while someone is talking or text is on its way. */
function HearingDots({ id }: { id: string }) {
  const level = useLevel();
  const hearing = !!level && level.meeting_id === id && (level.mic_speaking || level.system_speaking || level.pending > 0);
  return (
    <div className={cn('flex h-6 items-center gap-1 transition-opacity duration-200', hearing ? 'opacity-100' : 'opacity-0')} aria-hidden>
      {[0, 1, 2].map((i) => (
        <span key={i} className="size-1.5 animate-pulse rounded-full bg-live" style={{ animationDelay: `${i * 160}ms` }} />
      ))}
    </div>
  );
}

function Highlighted({ text, term }: { text: string; term: string }) {
  if (!term.trim()) return <>{text}</>;
  return (
    <>
      {splitMatches(text, term).map((part, i) =>
        part.hit ? (
          <mark key={i} data-hit className="rounded-[3px] bg-warning-soft px-px text-ink data-[current=true]:bg-warning data-[current=true]:text-panel">
            {part.text}
          </mark>
        ) : (
          <span key={i}>{part.text}</span>
        ),
      )}
    </>
  );
}

/** Rename a speaker everywhere, or hand one paragraph to someone else. */
function SpeakerLabel({ note, para, canAssign }: { note: MeetingDetail; para: Paragraph; canAssign: boolean }) {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState(para.name);
  const [adding, setAdding] = useState(false);
  const [fresh, setFresh] = useState('');
  const [working, setWorking] = useState(false);
  const speakers = speakerList(note.speakers);
  useEffect(() => {
    if (open) {
      setName(para.name);
      setAdding(false);
      setFresh('');
    }
  }, [open, para.name]);

  const run = async (work: () => Promise<unknown>, close = true) => {
    setWorking(true);
    try {
      await work();
      if (close) setOpen(false);
    } catch (e) {
      toast.error('Speaker not changed', { description: errorMessage(e) });
    } finally {
      setWorking(false);
    }
  };
  const rename = () => {
    const next = name.trim();
    if (!next || next === para.name) return setOpen(false);
    void run(() => api.notetaker.renameSpeaker(note.id, para.speaker, next));
  };
  const addAndAssign = () => {
    const next = fresh.trim();
    if (!next) return;
    void run(async () => {
      const key = await api.notetaker.addSpeaker(note.id, next);
      await api.notetaker.setLinesSpeaker(para.ids, key);
    });
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={`Speaker: ${para.name}. Rename or change`}
          className="-mx-1 rounded-md px-1 text-[13px] font-semibold leading-6 transition-colors hover:bg-surface-strong data-[state=open]:bg-surface-strong"
          style={{ color: speakerTone(para.speaker, note.speakers) }}
        >
          {para.name}
        </button>
      </PopoverTrigger>
      <PopoverContent className="w-[260px] p-2">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            rename();
          }}
        >
          <label className="block px-1 pb-1.5 text-xs font-medium text-ink-muted" htmlFor={`rename-${para.key}`}>
            Name everywhere in this note
          </label>
          <div className="flex gap-1.5">
            <input
              id={`rename-${para.key}`}
              value={name}
              maxLength={60}
              autoComplete="off"
              onChange={(e) => setName(e.target.value)}
              className="h-8 min-w-0 flex-1 rounded-lg border border-border bg-panel px-2.5 text-[14px] outline-none transition-colors focus:border-ink/40"
            />
            <Button type="submit" size="sm" variant="primary" disabled={working || !name.trim() || name.trim() === para.name}>
              Rename
            </Button>
          </div>
        </form>
        {canAssign && (
          <>
            <div className="-mx-2 my-2 h-px bg-border" />
            <div className="px-1 pb-1 text-xs font-medium text-ink-muted">This paragraph was said by</div>
            <div role="listbox" aria-label="Speaker of this paragraph" className="max-h-[200px] overflow-y-auto">
              {speakers.map((s) => (
                <button
                  key={s.key}
                  type="button"
                  role="option"
                  aria-selected={s.key === para.speaker}
                  disabled={working}
                  onClick={() => (s.key === para.speaker ? setOpen(false) : void run(() => api.notetaker.setLinesSpeaker(para.ids, s.key)))}
                  className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-[14px] transition-colors hover:bg-surface"
                >
                  <span className="size-2 shrink-0 rounded-full" style={{ background: speakerTone(s.key, note.speakers) }} />
                  <span className="min-w-0 flex-1 truncate">{s.name}</span>
                  {s.key === para.speaker && <Check className="size-4 text-ink" strokeWidth={2} />}
                </button>
              ))}
            </div>
            {adding ? (
              <form
                className="mt-1 flex gap-1.5"
                onSubmit={(e) => {
                  e.preventDefault();
                  addAndAssign();
                }}
              >
                <input
                  autoFocus
                  value={fresh}
                  maxLength={60}
                  placeholder="Name"
                  aria-label="New speaker name"
                  autoComplete="off"
                  onChange={(e) => setFresh(e.target.value)}
                  className="h-8 min-w-0 flex-1 rounded-lg border border-border bg-panel px-2.5 text-[14px] outline-none transition-colors placeholder:text-ink-faint focus:border-ink/40"
                />
                <Button type="submit" size="sm" disabled={working || !fresh.trim()}>
                  Add
                </Button>
              </form>
            ) : (
              <button
                type="button"
                onClick={() => setAdding(true)}
                className="mt-0.5 flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-[14px] text-ink-muted transition-colors hover:bg-surface hover:text-ink"
              >
                <Plus className="size-4" strokeWidth={1.8} /> Someone else
              </button>
            )}
          </>
        )}
      </PopoverContent>
    </Popover>
  );
}

function EditParagraph({ para, onDone }: { para: Paragraph; onDone: () => void }) {
  const [text, setText] = useState(para.text);
  const [saving, setSaving] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight + 2}px`;
  }, [text]);
  useEffect(() => {
    const el = area.current;
    el?.focus();
    el?.setSelectionRange(el.value.length, el.value.length);
  }, []);
  const save = async () => {
    const next = text.trim();
    if (!next || next === para.text) return onDone();
    setSaving(true);
    try {
      await api.notetaker.editLines(para.ids, next);
      onDone();
    } catch (e) {
      toast.error('Paragraph not saved', { description: errorMessage(e) });
      setSaving(false);
    }
  };
  return (
    <div className="mt-1">
      <textarea
        ref={area}
        rows={1}
        value={text}
        aria-label="Edit paragraph"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.stopPropagation();
            onDone();
          }
          if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) void save();
        }}
        className="block w-full resize-none rounded-xl border border-border-strong bg-card px-3 py-2 text-[15px] leading-[24px] text-ink outline-none focus:border-ink/40"
      />
      <div className="mt-2 flex items-center gap-2">
        <Button size="sm" variant="primary" disabled={saving || !text.trim()} onClick={() => void save()}>
          Save
        </Button>
        <Button size="sm" variant="ghost" disabled={saving} onClick={onDone}>
          Cancel
        </Button>
        <span className="ml-auto text-xs text-ink-muted">Ctrl + Enter to save</span>
      </div>
    </div>
  );
}

const ScriptParagraph = memo(function ScriptParagraph({
  note,
  para,
  term,
  editable,
  editing,
  playing,
  onEdit,
  onPlay,
}: {
  note: MeetingDetail;
  para: Paragraph;
  term: string;
  editable: boolean;
  editing: boolean;
  playing: boolean;
  onEdit: (key: string | null) => void;
  onPlay: (ms: number) => void;
}) {
  const remove = async () => {
    try {
      await api.notetaker.deleteLines(para.ids);
    } catch (e) {
      toast.error('Paragraph not deleted', { description: errorMessage(e) });
    }
  };
  return (
    <div className="group relative py-2.5" data-paragraph={para.startMs} data-key={para.key}>
      <div className="flex h-6 items-center gap-2">
        <SpeakerLabel note={note} para={para} canAssign={editable} />
        <span className={cn('text-xs tabular-nums', playing ? 'text-live-ink' : 'text-ink-muted')}>{timer(para.startMs)}</span>
        {note.has_audio && (
          <Tooltip content="Play from here">
            <button
              type="button"
              aria-label={`Play from ${timer(para.startMs)}`}
              onClick={() => onPlay(para.startMs)}
              className="flex size-6 items-center justify-center rounded-md text-ink-muted opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-surface-strong hover:text-ink focus-visible:opacity-100 group-hover:opacity-100"
            >
              <Play className="size-3 fill-current" strokeWidth={0} />
            </button>
          </Tooltip>
        )}
        {editable && !editing && (
          <div className="ml-auto opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover:opacity-100 has-[[data-state=open]]:opacity-100">
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button type="button" aria-label="Paragraph actions" className="flex size-6 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-strong hover:text-ink data-[state=open]:bg-surface-strong">
                  <MoreHorizontal className="size-4" />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onSelect={() => onEdit(para.key)}>
                  <PencilLine /> Edit text
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() =>
                    void navigator.clipboard.writeText(`${para.name}: ${para.text}`).then(
                      () => toast.success('Paragraph copied'),
                      () => toast.error('Could not copy'),
                    )
                  }
                >
                  <Copy /> Copy
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem destructive onSelect={() => void remove()}>
                  <Trash2 /> Delete paragraph
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )}
      </div>
      {editing ? (
        <EditParagraph para={para} onDone={() => onEdit(null)} />
      ) : (
        <p className="mt-0.5 select-text whitespace-pre-wrap break-words text-[15px] leading-[24px] text-ink/90">
          <Highlighted text={para.text} term={term} />
        </p>
      )}
    </div>
  );
});

/** While recording: your own words sit in a bubble, the other side reads as plain text. Words
 * still being worked out follow in a quieter tone until they are final. */
const LiveParagraph = memo(function LiveParagraph({ note, para }: { note: MeetingDetail; para: Paragraph }) {
  const mine = para.speaker === SPEAKER_ME;
  const words = (
    <>
      {para.text}
      {para.draft && <span className="text-ink-muted">{para.text ? ` ${para.draft}` : para.draft}</span>}
    </>
  );
  return (
    <div className="py-2">
      <SpeakerLabel note={note} para={para} canAssign={false} />
      {mine ? (
        <div className="mt-0.5">
          <p className="inline-block max-w-full select-text whitespace-pre-wrap break-words rounded-2xl rounded-tl-md bg-you-soft px-3.5 py-2 text-[15px] leading-[22px] text-ink">{words}</p>
        </div>
      ) : (
        <p className="mt-0.5 select-text whitespace-pre-wrap break-words text-[15px] leading-[24px] text-ink/90">{words}</p>
      )}
    </div>
  );
});

function PauseMark() {
  return (
    <div className="flex items-center gap-3 py-3 text-xs text-ink-muted" role="separator" aria-label="Recording was paused here">
      <span className="h-px flex-1 border-t border-dashed border-border-strong" />
      <Pause className="size-3" strokeWidth={2} />
      <span>Paused</span>
      <span className="h-px flex-1 border-t border-dashed border-border-strong" />
    </div>
  );
}

function PlayerStrip({ note, player }: { note: MeetingDetail; player: MeetingPlayer }) {
  const total = Math.max(1, note.recorded_ms);
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2.5">
      <button
        type="button"
        aria-label={player.playing ? 'Pause' : 'Play recording'}
        onClick={player.toggle}
        className="flex size-8 shrink-0 items-center justify-center rounded-full bg-ink text-panel transition-transform duration-150 hover:bg-ink/85 active:scale-95"
      >
        {player.loading ? <Spinner className="size-3.5 text-panel" /> : player.playing ? <Pause className="size-3.5 fill-current" strokeWidth={0} /> : <Play className="ml-px size-3.5 fill-current" strokeWidth={0} />}
      </button>
      <span className="shrink-0 text-xs tabular-nums text-ink-muted">
        {timer(player.position)} / {timer(note.recorded_ms)}
      </span>
      <Slider.Root
        className="relative flex h-8 min-w-[60px] flex-1 touch-none select-none items-center"
        min={0}
        max={total}
        step={250}
        value={[Math.min(player.position, total)]}
        onValueChange={([v]) => player.seek(v)}
        aria-label="Position in the recording"
      >
        <Slider.Track className="relative h-[3px] flex-1 rounded-full bg-track/60">
          <Slider.Range className="absolute h-full rounded-full bg-ink" />
        </Slider.Track>
        <Slider.Thumb className="block size-3 rounded-full bg-ink shadow-[0_1px_3px_rgb(0_0_0/0.3)] transition-transform hover:scale-125 focus-visible:scale-125" aria-label="Position" />
      </Slider.Root>
    </div>
  );
}

export function TranscriptTab({ note, drafts, player, onOpenSettings }: { note: MeetingDetail; drafts: MeetingInterim[]; player: MeetingPlayer; onOpenSettings?: () => void }) {
  const live = useLive();
  const { settings } = useSettings();
  const recording = note.recording;
  const editable = !note.recording && !note.busy;
  const settled = useMemo(() => paragraphs(note.segments, note.speakers), [note.segments, note.speakers]);
  // Words in progress change several times a second, so only the last paragraph is rebuilt for them.
  const paras = useMemo(() => withDrafts(settled, drafts, note.speakers), [settled, drafts, note.speakers]);
  const marks = useMemo(() => pauseMarks(note.takes), [note.takes]);
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const [away, setAway] = useState(false);
  const [scrolled, setScrolled] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [finding, setFinding] = useState(false);
  const [term, setTerm] = useState('');
  const [hit, setHit] = useState(0);
  const [hits, setHits] = useState(0);
  const [hintClosed, closeHint] = useDismissed(HINT_KEY);
  const findInput = useRef<HTMLInputElement>(null);

  const onScroll = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const gap = el.scrollHeight - el.scrollTop - el.clientHeight;
    pinned.current = gap < 48;
    // Only a live transcript grows; a finished one has no latest line to jump to.
    setAway(recording && gap > 160);
    setScrolled(el.scrollTop > 4);
  }, [recording]);

  const toBottom = useCallback((smooth: boolean) => {
    const el = scroller.current;
    if (!el) return;
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    el.scrollTo({ top: el.scrollHeight, behavior: smooth && !reduced ? 'smooth' : 'auto' });
  }, []);

  // New live text keeps the view at the bottom, unless the user scrolled up to read. Text can
  // land in any paragraph (a late answer belongs further up), so all of it counts.
  const written = useMemo(() => settled.reduce((n, p) => n + p.text.length, 0), [settled]);
  const tail = `${paras.length}:${written}:${drafts.map((d) => d.text.length).join()}`;
  useLayoutEffect(() => {
    if (recording && pinned.current) toBottom(false);
    onScroll();
  }, [tail, recording, toBottom, onScroll]);

  // Find: count the matches and bring the current one into view.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const found = Array.from(el.querySelectorAll<HTMLElement>('mark[data-hit]'));
    setHits(found.length);
    const index = found.length ? ((hit % found.length) + found.length) % found.length : 0;
    found.forEach((m, i) => m.setAttribute('data-current', String(i === index)));
    found[index]?.scrollIntoView({ block: 'center' });
  }, [term, hit, paras, finding]);

  useEffect(() => {
    if (finding) findInput.current?.focus();
    else setTerm('');
  }, [finding]);

  const copy = async () => {
    try {
      await api.notetaker.copy(note.id, 'transcript');
      toast.success('Transcript copied');
    } catch (e) {
      toast.error('Nothing copied', { description: errorMessage(e) });
    }
  };

  const playingKey = useMemo(() => {
    if (!player.playing) return null;
    let current: string | null = null;
    for (const p of paras) {
      if (p.startMs <= player.position + 250) current = p.key;
      else break;
    }
    return current;
  }, [player.playing, player.position, paras]);

  // Playback carries the transcript along, unless the reader has scrolled somewhere else.
  useEffect(() => {
    const el = scroller.current;
    if (!el || !playingKey) return;
    const row = el.querySelector<HTMLElement>(`[data-key="${CSS.escape(playingKey)}"]`);
    if (!row) return;
    const view = el.getBoundingClientRect();
    const box = row.getBoundingClientRect();
    const reach = view.height / 2;
    if (box.bottom < view.top - reach || box.top > view.bottom + reach) return;
    if (box.top >= view.top && box.bottom <= view.bottom - 24) return;
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    el.scrollTo({ top: el.scrollTop + box.top - view.top - 16, behavior: reduced ? 'auto' : 'smooth' });
  }, [playingKey]);

  const liveNotice = recording && live?.meeting_id === note.id ? live.notice : null;
  const showHint = recording && !hintClosed && settings?.notetaker_second_pass !== false;

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* The player's solid button needs air around it; the plain timer and text rows do not. */}
      <div className={cn('flex shrink-0 items-center gap-1 border-b border-border', !recording && note.has_audio ? 'h-14' : 'h-10')}>
        {recording ? (
          <div className="flex min-w-0 flex-1 items-center gap-2 text-[13px] font-medium text-ink-muted">
            <Clock className="size-[15px]" strokeWidth={1.8} />
            <LiveTimer />
          </div>
        ) : note.has_audio ? (
          <PlayerStrip note={note} player={player} />
        ) : (
          <div className="min-w-0 flex-1 truncate text-[13px] text-ink-muted">
            {note.audio_deleted_at ? `Recording deleted on ${fullDate(note.audio_deleted_at)}` : note.recorded_ms > 0 ? `${timer(note.recorded_ms)} recorded` : ''}
          </div>
        )}
        {paras.length > 0 && (
          <>
            {!recording && (
              <Tooltip content="Find in transcript">
                <IconButton label="Find in transcript" active={finding} onClick={() => setFinding((v) => !v)}>
                  <Search strokeWidth={1.8} />
                </IconButton>
              </Tooltip>
            )}
            <Tooltip content="Copy transcript">
              <IconButton label="Copy transcript" onClick={() => void copy()}>
                <Copy strokeWidth={1.8} />
              </IconButton>
            </Tooltip>
          </>
        )}
      </div>

      {finding && (
        <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border">
          <Search className="size-[15px] shrink-0 text-ink-faint" strokeWidth={1.8} />
          <input
            ref={findInput}
            value={term}
            placeholder="Find in transcript"
            aria-label="Find in transcript"
            onChange={(e) => {
              setTerm(e.target.value);
              setHit(0);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') setHit((h) => h + (e.shiftKey ? -1 : 1));
              if (e.key === 'Escape') {
                e.stopPropagation();
                setFinding(false);
              }
            }}
            className="ml-1.5 h-8 min-w-0 flex-1 bg-transparent text-[14px] outline-none placeholder:text-ink-faint"
          />
          <span className="shrink-0 px-1 text-xs tabular-nums text-ink-muted" aria-live="polite">
            {term.trim() ? (hits ? `${(((hit % hits) + hits) % hits) + 1} of ${hits}` : 'No matches') : ''}
          </span>
          <IconButton label="Previous match" disabled={!hits} onClick={() => setHit((h) => h - 1)}>
            <ChevronUp strokeWidth={1.8} />
          </IconButton>
          <IconButton label="Next match" disabled={!hits} onClick={() => setHit((h) => h + 1)}>
            <ChevronDown strokeWidth={1.8} />
          </IconButton>
          <IconButton label="Close find" onClick={() => setFinding(false)}>
            <X strokeWidth={1.8} />
          </IconButton>
        </div>
      )}

      <div className="relative min-h-0 flex-1">
        <div ref={scroller} onScroll={onScroll} className="h-full overflow-y-auto overscroll-contain pb-6 pr-1 pt-2">
          {liveNotice && (
            <div className="mb-2 mt-1 flex items-start gap-3 rounded-xl bg-warning-soft px-3.5 py-2.5 text-[13px] leading-5 text-warning" role="status">
              <span className="min-w-0 flex-1">{liveNotice}</span>
              {onOpenSettings && (
                <button type="button" onClick={onOpenSettings} className="shrink-0 font-semibold underline underline-offset-2">
                  Settings
                </button>
              )}
            </div>
          )}
          {showHint && (
            <div className="mb-1 mt-1 flex items-center gap-2 rounded-xl bg-surface px-3.5 py-2 text-[13px] leading-5 text-ink-muted">
              <span className="min-w-0 flex-1">After the meeting, the transcript is improved from the saved recording.</span>
              <button type="button" aria-label="Dismiss" onClick={closeHint} className="-mr-1.5 flex size-6 shrink-0 items-center justify-center rounded-md transition-colors hover:bg-surface-strong hover:text-ink">
                <X className="size-3.5" />
              </button>
            </div>
          )}

          {paras.length === 0 ? (
            <div className="pt-6">
              {recording ? (
                <>
                  <p className="font-display text-[19px] italic text-ink-muted">Listening…</p>
                  {live && live.meeting_id === note.id && !live.live_text && !liveNotice && (
                    <p className="mt-2 text-[14px] text-ink-muted">Live transcript is off. The transcript is written from the recording when you stop.</p>
                  )}
                </>
              ) : note.status === 'processing' || note.busy ? (
                <p className="flex items-center gap-2.5 text-[14px] text-ink-muted">
                  <Spinner /> Writing the transcript from the recording…
                </p>
              ) : (
                <>
                  <p className="text-[15px] font-medium text-ink">No transcript</p>
                  <p className="mt-1 text-[14px] text-ink-muted">{note.failure ?? (note.has_audio ? 'No speech was found in this recording.' : 'Nothing was recorded for this note.')}</p>
                </>
              )}
            </div>
          ) : (
            paras.map((p, i) => {
              const before = paras[i - 1];
              const paused = marks.some((m) => p.startMs >= m && (!before || before.startMs < m));
              return (
                <div key={p.key}>
                  {paused && i > 0 && <PauseMark />}
                  {recording ? (
                    <LiveParagraph note={note} para={p} />
                  ) : (
                    <ScriptParagraph note={note} para={p} term={term} editable={editable} editing={editing === p.key} playing={playingKey === p.key} onEdit={setEditing} onPlay={player.play} />
                  )}
                </div>
              );
            })
          )}
          {recording && <HearingDots id={note.id} />}
        </div>
        <div className={cn('pointer-events-none absolute inset-x-0 top-0 h-6 bg-gradient-to-b from-panel to-transparent transition-opacity duration-200', scrolled ? 'opacity-100' : 'opacity-0')} />
        <button
          type="button"
          aria-label="Jump to the latest"
          tabIndex={away ? 0 : -1}
          onClick={() => {
            pinned.current = true;
            toBottom(true);
          }}
          className={cn(
            'absolute bottom-3 left-1/2 flex size-9 -translate-x-1/2 items-center justify-center rounded-full bg-ink text-panel shadow-pill transition-[opacity,transform] duration-200 ease-out hover:bg-ink/85',
            away ? 'opacity-100' : 'pointer-events-none translate-y-2 opacity-0',
          )}
        >
          <ArrowDown className="size-4" strokeWidth={2} />
        </button>
      </div>
    </div>
  );
}

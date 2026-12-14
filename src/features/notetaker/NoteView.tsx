import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { motion } from 'motion/react';
import { toast } from 'sonner';
import { ArrowLeft, AudioLines, CalendarDays, ChevronDown, ChevronUp, Copy, FileText, Folder, FolderPlus, Lightbulb, MoreHorizontal, PanelRightOpen, RotateCcw, Settings2, Sparkles, Trash2, VolumeX } from 'lucide-react';
import { api, errorMessage, type MeetingDetail } from '@/lib/api';
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogTitle } from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Spinner } from '@/components/ui/misc';
import { Tooltip } from '@/components/ui/tooltip';
import { bytesLabel, dayLabel, timeLabel } from '@/features/history/format';
import { useSettings } from '@/features/settings/settings-context';
import { navigateChoice } from '@/lib/choice-navigation';
import { IS_MAC } from '@/lib/platform';
import { transition } from '@/lib/motion';
import { useToday } from '@/lib/useToday';
import { cn } from '@/lib/utils';
import { AskBar, AskChips, ChatThread } from './Ask';
import { FolderPicker } from './folders';
import { useChat, useDraft, useFolders, useNote } from './hooks';
import { refreshLive, useLive } from './live';
import { durationLabel, looksAccidental, noteTitle, readMinutes, spokenChars, stageLabel, SUMMARY_MIN_CHARS } from './model';
import { Chip, IconButton, LiveBars, Markdown } from './parts';
import { useMeetingPlayer } from './player';
import { TranscriptTab } from './Transcript';

type Tab = 'notes' | 'transcript' | 'summary';

const LIVE_CHIPS = ['What did I miss?', 'Summarize so far', 'List action items so far'];
const DONE_CHIPS = ['Write a follow-up email', 'List action items', 'Identify blind spots'];

export type NoteViewProps = {
  id: string;
  /** `page` sits inside the main window; `notepad` is the docked window and owns its title bar. */
  variant: 'page' | 'notepad';
  onBack: () => void;
  /** The note was deleted. */
  onGone: () => void;
  onPrev?: () => void;
  onNext?: () => void;
  onPopOut?: () => void;
  onOpenSettings?: () => void;
  /** Extra controls at the right end of the top row (window buttons in the Notepad). */
  trailing?: React.ReactNode;
};

function typing(target: EventTarget | null) {
  return target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
}

/** The note's title. A long one wraps, up to three lines, and the field grows with its text. */
function TitleField({ value, placeholder, large, onChange, onCommit }: { value: string; placeholder: string; large: boolean; onChange: (value: string) => void; onCommit: () => void }) {
  const area = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    const fit = () => {
      el.style.height = 'auto';
      el.style.height = `${el.scrollHeight}px`;
    };
    fit();
    // The wrap changes with the width, so the height is measured again when the column resizes.
    const observer = new ResizeObserver(fit);
    if (el.parentElement) observer.observe(el.parentElement);
    return () => observer.disconnect();
  }, [value, placeholder, large]);
  return (
    <textarea
      ref={area}
      rows={1}
      value={value}
      onChange={(e) => onChange(e.target.value.replace(/\s*\n\s*/g, ' '))}
      onBlur={(e) => {
        onCommit();
        e.currentTarget.scrollTop = 0;
      }}
      onKeyDown={(e) => {
        if (e.key === 'Enter') {
          e.preventDefault();
          e.currentTarget.blur();
        }
      }}
      maxLength={200}
      spellCheck={false}
      aria-label="Note title"
      placeholder={placeholder}
      className={cn(
        'mt-3 block max-h-[3.45em] w-full shrink-0 resize-none overflow-y-auto bg-transparent font-display tracking-[-0.01em] text-ink outline-none [scrollbar-width:none] placeholder:text-ink-faint [&::-webkit-scrollbar]:hidden',
        large ? 'text-[36px]/[1.15]' : 'text-[32px]/[1.15]',
      )}
    />
  );
}

function NotesTab({ note }: { note: MeetingDetail }) {
  const draft = useDraft(note.notes, (notes) => api.notetaker.update(note.id, { notes }));
  return (
    <div className="flex h-full min-h-0 flex-col">
      <textarea
        value={draft.value}
        onChange={(e) => draft.change(e.target.value)}
        onBlur={draft.flush}
        maxLength={200_000}
        spellCheck
        aria-label="My thoughts"
        placeholder={note.recording ? 'Write your notes here. A separate summary is written at the end.' : 'Write your notes here.'}
        className="min-h-0 flex-1 resize-none bg-transparent pb-4 pr-1 pt-4 text-[15px] leading-[24px] text-ink outline-none placeholder:text-ink-faint"
      />
      <p className="shrink-0 pb-1 text-xs leading-4 text-ink-muted">
        {note.recording ? 'Always get consent when transcribing others.' : 'Your notes shape the summary and the answers. They stay on this computer.'}
      </p>
    </div>
  );
}

function SummaryTab({ note }: { note: MeetingDetail }) {
  const { settings } = useSettings();
  const [asking, setAsking] = useState(false);
  const generate = async () => {
    setAsking(true);
    try {
      await api.notetaker.summarize(note.id);
    } catch (e) {
      toast.error('Summary not started', { description: errorMessage(e) });
    } finally {
      setAsking(false);
    }
  };
  const copy = async () => {
    try {
      await api.notetaker.copy(note.id, 'summary');
      toast.success('Summary copied');
    } catch (e) {
      toast.error('Nothing copied', { description: errorMessage(e) });
    }
  };
  const writing = note.summary_status === 'pending' || note.stage === 'summarizing';
  const summary = note.summary?.trim() ?? '';
  const hasMaterial = note.segments.length > 0 || note.notes.trim() !== '';

  if (summary && !writing) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border">
          <div className="flex min-w-0 flex-1 items-center gap-2 text-xs font-medium uppercase tracking-[0.08em] text-ink-muted">
            <Lightbulb className="size-[15px]" strokeWidth={1.8} />
            {readMinutes(summary)} min read
          </div>
          <Tooltip content="Write the summary again">
            <IconButton label="Write the summary again" disabled={asking || note.recording || note.busy} onClick={() => void generate()}>
              <RotateCcw strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
          <Tooltip content="Copy summary">
            <IconButton label="Copy summary" onClick={() => void copy()}>
              <Copy strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-6 pr-1 pt-4">
          <Markdown source={summary} />
          {note.summary_status === 'failed' && <p className="mt-4 text-[13px] text-warning">The last attempt to rewrite this summary failed. This is the earlier version.</p>}
        </div>
      </div>
    );
  }

  let title = 'No summary yet';
  let body = 'Summaries appear when a meeting ends.';
  let action: React.ReactNode = null;
  const button = (label: string) => (
    <Button variant="primary" className="mt-5 rounded-full px-5" disabled={asking} onClick={() => void generate()}>
      <Sparkles /> {label}
    </Button>
  );
  if (writing) {
    return (
      <div className="pt-6" role="status" aria-label="Writing the summary">
        <p className="flex items-center gap-2.5 text-[14px] text-ink-muted">
          <Spinner /> Writing the summary{note.progress != null && note.stage === 'summarizing' ? ` ${Math.round(note.progress * 100)}%` : ''}…
        </p>
        <div className="mt-5 space-y-3" aria-hidden>
          {[92, 100, 78, 0, 40, 96, 84].map((w, i) => (w ? <div key={i} className="h-3 animate-pulse rounded-full bg-surface-strong" style={{ width: `${w}%`, animationDelay: `${i * 90}ms` }} /> : <div key={i} className="h-2" />))}
        </div>
      </div>
    );
  }
  if (note.recording) {
    // Defaults above.
  } else if (note.status === 'processing' || note.busy) {
    body = 'The summary is written once the transcript is ready.';
  } else if (note.summary_status === 'failed') {
    title = 'The summary could not be written';
    body = 'Check the chat model in Notetaker settings, then try again.';
    action = button('Try again');
  } else if (!hasMaterial) {
    body = 'There is nothing to summarize in this note.';
  } else {
    title = 'Not auto-generated';
    body =
      settings?.notetaker_auto_summary === false
        ? 'Automatic summaries are turned off in Notetaker settings.'
        : spokenChars(note) < SUMMARY_MIN_CHARS
          ? 'This meeting was too short for an automatic summary.'
          : 'No chat model was ready when this meeting ended.';
    action = button('Generate summary');
  }
  return (
    <div className="pt-6">
      <p className={cn('text-ink', title === 'Not auto-generated' ? 'text-xs font-medium uppercase tracking-[0.08em] text-ink-muted' : 'text-[15px] font-medium')}>{title}</p>
      <p className="mt-1 max-w-[440px] text-[14px] leading-5 text-ink-muted">{body}</p>
      {action}
    </div>
  );
}

/** What went wrong after the recording, with a way to try again. Work in progress is shown
 * next to the date instead, so nothing jumps while a note is written up. */
function FailureRow({ note, onRetranscribe }: { note: MeetingDetail; onRetranscribe: () => void }) {
  if (!note.failure || note.recording || note.status === 'processing' || note.busy) return null;
  return (
    <div className="mt-4 flex items-start gap-3 rounded-xl bg-warning-soft px-3.5 py-2.5 text-[13px] leading-5 text-warning" role="status">
      <span className="min-w-0 flex-1">{note.failure}</span>
      {note.has_audio && (
        <button type="button" onClick={onRetranscribe} className="shrink-0 font-semibold underline underline-offset-2">
          Try again
        </button>
      )}
    </div>
  );
}

export function NoteView({ id, variant, onBack, onGone, onPrev, onNext, onPopOut, onOpenSettings, trailing }: NoteViewProps) {
  const { note, drafts, missing, error, reload } = useNote(id);
  const chat = useChat(id);
  const live = useLive();
  const today = useToday();
  const { folders } = useFolders();
  const player = useMeetingPlayer(id, note?.recorded_ms ?? 0);
  const [tab, setTab] = useState<Tab | null>(null);
  const [chatOpen, setChatOpen] = useState(false);
  const [confirm, setConfirm] = useState<'note' | 'audio' | null>(null);
  const [working, setWorking] = useState(false);
  const [kept, setKept] = useState(false);
  const askInput = useRef<HTMLTextAreaElement>(null);
  const notepad = variant === 'notepad';

  // A fresh note opens where the work is: your notes while recording, the summary afterwards.
  useEffect(() => {
    setTab(null);
    setChatOpen(false);
    setKept(false);
  }, [id]);
  useEffect(() => {
    if (note && tab === null) setTab(note.recording ? 'notes' : 'summary');
  }, [note, tab]);
  useEffect(() => {
    if (missing) onGone();
  }, [missing, onGone]);

  const title = useDraft(note?.title ?? '', (value) => api.notetaker.update(id, { title: value }), 900);

  const act = useCallback(async (work: () => Promise<unknown>, failed: string) => {
    setWorking(true);
    try {
      await work();
      await refreshLive();
    } catch (e) {
      toast.error(failed, { description: errorMessage(e) });
    } finally {
      setWorking(false);
    }
  }, []);
  const stop = () => act(() => api.notetaker.stop(), 'Could not stop');
  const resume = () => act(() => api.notetaker.resume(id), 'Could not resume');
  const retranscribe = () => act(() => api.notetaker.retranscribe(id), 'Could not transcribe again');
  const summarize = () => act(() => api.notetaker.summarize(id), 'Summary not started');
  const copy = async (kind: 'markdown' | 'transcript', done: string) => {
    try {
      await api.notetaker.copy(id, kind);
      toast.success(done);
    } catch (e) {
      toast.error('Nothing copied', { description: errorMessage(e) });
    }
  };
  const remove = async (audioOnly: boolean) => {
    setConfirm(null);
    player.pause();
    try {
      await api.notetaker.remove(id, audioOnly);
      if (audioOnly) toast.success('Recording deleted. The transcript is kept.');
      else onGone();
    } catch (e) {
      toast.error(audioOnly ? 'Recording not deleted' : 'Note not deleted', { description: errorMessage(e) });
    }
  };

  // Escape steps back (chat, then the note); J and K move between notes, as in a reader.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return;
      if (document.querySelector('[role="dialog"],[role="alertdialog"],[role="menu"],[data-radix-popper-content-wrapper]')) return;
      if (e.key === 'Escape') {
        if (typing(e.target)) return (e.target as HTMLElement).blur();
        if (chatOpen) return setChatOpen(false);
        if (!notepad) onBack();
        return;
      }
      if (typing(e.target) || notepad) return;
      if (e.key === 'j' || e.key === 'J') onNext?.();
      if (e.key === 'k' || e.key === 'K') onPrev?.();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [chatOpen, notepad, onBack, onNext, onPrev]);

  const header = (
    <div className={cn('flex h-11 shrink-0 select-none items-center gap-0.5', notepad && (IS_MAC ? 'pl-[76px]' : 'pl-2'))} data-tauri-drag-region={notepad || undefined}>
      <Tooltip content={notepad ? 'Open in Dictation HUD' : 'All notes'}>
        <IconButton label={notepad ? 'Open in Dictation HUD' : 'Back to all notes'} onClick={onBack}>
          <ArrowLeft strokeWidth={1.8} />
        </IconButton>
      </Tooltip>
      {note && (
        <DropdownMenu>
          <Tooltip content="More actions">
            <DropdownMenuTrigger asChild>
              <IconButton label="More actions" className="data-[state=open]:bg-surface-strong data-[state=open]:text-ink">
                <MoreHorizontal strokeWidth={1.8} />
              </IconButton>
            </DropdownMenuTrigger>
          </Tooltip>
          <DropdownMenuContent align="start" className="min-w-[220px]">
            <DropdownMenuItem onSelect={() => void copy('markdown', 'Note copied as Markdown')}>
              <FileText /> Copy as Markdown
            </DropdownMenuItem>
            {note.segments.length > 0 && (
              <DropdownMenuItem onSelect={() => void copy('transcript', 'Transcript copied')}>
                <Copy /> Copy transcript
              </DropdownMenuItem>
            )}
            {!note.recording && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem disabled={note.busy || (note.segments.length === 0 && !note.notes.trim())} onSelect={() => void summarize()}>
                  <Sparkles /> {note.summary ? 'Write the summary again' : 'Generate summary'}
                </DropdownMenuItem>
                {note.has_audio && (
                  <DropdownMenuItem disabled={note.busy} onSelect={() => void retranscribe()}>
                    <AudioLines /> Transcribe again
                  </DropdownMenuItem>
                )}
              </>
            )}
            {onOpenSettings && (
              <DropdownMenuItem onSelect={onOpenSettings}>
                <Settings2 /> Notetaker settings
              </DropdownMenuItem>
            )}
            <DropdownMenuSeparator />
            {note.has_audio && !note.recording && (
              <DropdownMenuItem disabled={note.busy} onSelect={() => setConfirm('audio')}>
                <VolumeX /> Delete recording
              </DropdownMenuItem>
            )}
            <DropdownMenuItem destructive onSelect={() => setConfirm('note')}>
              <Trash2 /> Delete note
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      <div className="h-full min-w-4 flex-1" data-tauri-drag-region={notepad || undefined} />
      {!notepad && (
        <>
          <Tooltip content="Previous note (K)">
            <IconButton label="Previous note" disabled={!onPrev} onClick={onPrev}>
              <ChevronUp strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
          <Tooltip content="Next note (J)">
            <IconButton label="Next note" disabled={!onNext} onClick={onNext}>
              <ChevronDown strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
          {onPopOut && (
            <Tooltip content="Open in the Notepad window">
              <IconButton label="Open in the Notepad window" onClick={onPopOut}>
                <PanelRightOpen strokeWidth={1.8} />
              </IconButton>
            </Tooltip>
          )}
        </>
      )}
      {trailing}
    </div>
  );

  if (!note) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <div className={cn('flex flex-1 flex-col items-center justify-center gap-3 text-center', notepad ? 'px-6' : 'px-10')}>
          {error ? (
            <>
              <p className="text-[15px] font-medium">This note could not be opened</p>
              <p className="max-w-[420px] break-words text-[14px] text-ink-muted">{error}</p>
              <Button onClick={reload}>Try again</Button>
            </>
          ) : (
            <Spinner />
          )}
        </div>
      </div>
    );
  }

  const recording = note.recording;
  const folder = folders.find((f) => f.id === note.folder_id);
  const accidental = !kept && !note.busy && note.status === 'complete' && looksAccidental(note);
  const canResume = !recording && !live && note.status !== 'recording';
  const stage = !recording && (note.status === 'processing' || note.busy) ? stageLabel(note) : null;
  const tabs: { id: Tab; label: string; icon?: React.ReactNode }[] = [
    { id: 'notes', label: 'My thoughts' },
    { id: 'transcript', label: 'Transcript', icon: recording ? <LiveBars className="h-3" bars={3} /> : undefined },
    { id: 'summary', label: 'Summary', icon: <Sparkles className="size-[14px]" strokeWidth={1.8} /> },
  ];
  const current = tab ?? (recording ? 'notes' : 'summary');
  const pad = notepad ? 'px-6' : 'px-4 md:px-10';

  return (
    <div className="flex h-full min-h-0 flex-col">
      {header}
      <div className={cn('mx-auto flex min-h-0 w-full flex-1 flex-col', !notepad && 'max-w-[820px]', pad)}>
        <TitleField
          value={title.value}
          large={!notepad}
          placeholder={recording || note.status === 'processing' ? 'New note' : 'Untitled note'}
          onChange={title.change}
          onCommit={title.flush}
        />
        <div className="mt-3 flex shrink-0 flex-wrap items-center gap-2">
          <Chip as="span">
            <CalendarDays strokeWidth={1.8} />
            {dayLabel(note.created_at, today)}, {timeLabel(note.created_at)}
          </Chip>
          <FolderPicker noteId={note.id} folderId={note.folder_id} folders={folders}>
            {folder ? (
              <Chip aria-label={`Folder: ${folder.name}. Change`}>
                <Folder strokeWidth={1.8} />
                <span className="truncate">{folder.name}</span>
              </Chip>
            ) : (
              <Chip dashed>
                <FolderPlus strokeWidth={1.8} />
                Add folder
              </Chip>
            )}
          </FolderPicker>
          {stage ? (
            <span role="status" className="flex h-7 items-center gap-1.5 text-[13px] font-medium tabular-nums text-ink-muted">
              <Spinner className="size-3.5" />
              {stage}…
            </span>
          ) : (
            !recording && note.recorded_ms > 0 && <span className="text-[13px] text-ink-muted">{durationLabel(note.recorded_ms)}</span>
          )}
        </div>

        <FailureRow note={note} onRetranscribe={() => void retranscribe()} />
        {accidental && (
          <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2 rounded-xl border border-border bg-card px-4 py-3">
            <div className="min-w-0 flex-1">
              <p className="text-[14px] font-semibold">Started by mistake?</p>
              <p className="text-[13px] text-ink-muted">This recording is only {Math.max(1, Math.round(note.recorded_ms / 1000))} seconds long.</p>
            </div>
            <div className="flex gap-2">
              <Button size="sm" variant="danger-ghost" onClick={() => void remove(false)}>
                Discard
              </Button>
              <Button size="sm" onClick={() => setKept(true)}>
                Keep
              </Button>
            </div>
          </div>
        )}

        {chatOpen ? (
          <div className="mt-3 min-h-0 flex-1">
            <ChatThread
              chat={chat}
              meetingId={id}
              title="Ask about this note"
              onClose={() => setChatOpen(false)}
              empty={recording ? 'Ask about what has been said so far. Answers use the live transcript and your notes.' : 'Ask anything about this meeting. Answers use the transcript, the summary and your notes.'}
            />
          </div>
        ) : (
          <>
            <div role="tablist" aria-label="Note sections" className="mt-5 flex shrink-0 items-center gap-6 border-b border-border">
              {tabs.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  role="tab"
                  id={`note-tab-${t.id}`}
                  aria-selected={current === t.id}
                  aria-controls="note-panel"
                  tabIndex={current === t.id ? 0 : -1}
                  onKeyDown={navigateChoice}
                  onClick={() => setTab(t.id)}
                  className={cn('relative flex items-center gap-1.5 pb-2.5 text-[15px] font-medium transition-colors', current === t.id ? 'text-ink' : 'text-ink-muted hover:text-ink')}
                >
                  {t.icon}
                  {t.label}
                  {current === t.id && <motion.span layoutId={`note-tab-${variant}`} className="absolute inset-x-0 -bottom-px h-[2px] rounded-full bg-ink" transition={transition.layout} />}
                </button>
              ))}
            </div>
            <div id="note-panel" role="tabpanel" aria-labelledby={`note-tab-${current}`} className="min-h-0 flex-1">
              {current === 'notes' && <NotesTab note={note} />}
              {current === 'transcript' && <TranscriptTab note={note} drafts={drafts} player={player} onOpenSettings={onOpenSettings} />}
              {current === 'summary' && <SummaryTab note={note} />}
            </div>
          </>
        )}

        <div className="shrink-0 pb-4 pt-2">
          <AskChips chat={chat} chips={recording ? LIVE_CHIPS : DONE_CHIPS} onAsked={() => setChatOpen(true)} className="mb-2" />
          <div className="flex items-end gap-2">
            {recording ? (
              <Tooltip content="Stop recording" side="top">
                <button
                  type="button"
                  onClick={() => void stop()}
                  disabled={working}
                  className="flex h-11 shrink-0 items-center gap-2 rounded-full border border-border bg-card px-4 text-[14px] font-semibold text-ink transition-[background-color,border-color,transform] duration-150 hover:border-border-strong hover:bg-surface active:scale-[0.97] disabled:opacity-60"
                >
                  {working ? <Spinner className="size-3.5" /> : <span className="size-2.5 rounded-[3px] bg-live" />}
                  Stop
                </button>
              </Tooltip>
            ) : (
              canResume && (
                <Tooltip content="Record more into this note" side="top">
                  <button
                    type="button"
                    onClick={() => void resume()}
                    disabled={working}
                    className="flex h-11 shrink-0 items-center gap-2 rounded-full border border-border bg-card px-4 text-[14px] font-semibold text-ink transition-[background-color,border-color,transform] duration-150 hover:border-border-strong hover:bg-surface active:scale-[0.97] disabled:opacity-60"
                  >
                    {working ? <Spinner className="size-3.5" /> : <span className="size-3 rounded-full border-2 border-live" />}
                    Resume
                  </button>
                </Tooltip>
              )
            )}
            <AskBar chat={chat} inputRef={askInput} placeholder={recording ? 'Ask anything about this meeting so far' : 'Ask anything about this meeting'} onAsked={() => setChatOpen(true)} />
          </div>
        </div>
      </div>

      <AlertDialog open={confirm !== null} onOpenChange={(open) => !open && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>{confirm === 'audio' ? 'Delete the recording?' : `Delete “${noteTitle(note)}”?`}</AlertDialogTitle>
          <AlertDialogDescription>
            {confirm === 'audio'
              ? `The recording (${bytesLabel(note.audio_bytes)}) is removed from this computer. The transcript, summary and your notes are kept, but the transcript can no longer be played or transcribed again.`
              : `The note, its transcript${note.has_audio ? ', its recording' : ''} and its chat are permanently deleted from this computer. This cannot be undone.`}
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction destructive onClick={() => void remove(confirm === 'audio')}>
              {confirm === 'audio' ? 'Delete recording' : 'Delete note'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

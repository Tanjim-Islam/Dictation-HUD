import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import { Dialog as DialogPrimitive } from 'radix-ui';
import { toast } from 'sonner';
import { ArrowLeft, FileText, Folder, FolderPlus, MessageSquare, MoreHorizontal, PanelRightOpen, PencilLine, Plus, Search, Settings2, Trash2 } from 'lucide-react';
import { api, errorMessage, onMeetingChange, type MeetingFolder, type MeetingItem } from '@/lib/api';
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogTitle } from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Command, CommandItem, CommandList } from '@/components/ui/popover';
import { Spinner } from '@/components/ui/misc';
import { Tooltip } from '@/components/ui/tooltip';
import { UnderlineTabs } from '@/components/page';
import { dayKey, dayLabel, fullDate, timeLabel } from '@/features/history/format';
import { transition } from '@/lib/motion';
import { useToday } from '@/lib/useToday';
import { cn } from '@/lib/utils';
import { AskBar, AskChips, ChatThread } from './Ask';
import { FolderPicker } from './folders';
import { useChat, useFolders } from './hooks';
import { refreshLive, useLive } from './live';
import { durationLabel, noteTitle, stageLabel } from './model';
import { IconButton, LiveBars, LiveTimer } from './parts';
import { NoteView } from './NoteView';

const PAGE = 100;
const inTauri = '__TAURI_INTERNALS__' in window;
const HUB_CHIPS = ['What did I agree to do this week?', 'Summarize my recent meetings', 'Which decisions are still open?'];

function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setV(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return v;
}

/** The notes list (optionally one folder's), kept current as notes change. */
function useNotes(folderId: string | null) {
  const [items, setItems] = useState<MeetingItem[] | null>(null);
  const [more, setMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const shown = useRef(PAGE);
  const run = useRef(0);

  const reload = useCallback(async () => {
    const mine = ++run.current;
    try {
      const rows = await api.notetaker.list({ folder_id: folderId ?? undefined, limit: shown.current + 1 });
      if (mine !== run.current) return;
      setMore(rows.length > shown.current);
      setItems(rows.slice(0, shown.current));
      setError(null);
    } catch (e) {
      if (mine === run.current) setError(errorMessage(e));
    }
  }, [folderId]);

  useEffect(() => {
    shown.current = PAGE;
    setItems(null);
    void reload();
    let timer = 0;
    const un = onMeetingChange(() => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => void reload(), 120);
    });
    return () => {
      window.clearTimeout(timer);
      void un.then((f) => f());
    };
  }, [reload]);

  const loadMore = useCallback(() => {
    shown.current += PAGE;
    void reload();
  }, [reload]);
  return { items, more, error, reload, loadMore };
}

function RowIcon({ item }: { item: MeetingItem }) {
  if (item.status === 'recording') return <LiveBars className="h-4 w-[18px] justify-center" />;
  if (item.status === 'processing' || item.stage) return <Spinner className="size-[16px]" />;
  return <FileText className="size-[18px] text-ink-muted" strokeWidth={1.6} />;
}

const NoteRow = memo(function NoteRow({
  item,
  folders,
  showFolder,
  onOpen,
  onHover,
  onDelete,
}: {
  item: MeetingItem;
  folders: MeetingFolder[];
  showFolder: boolean;
  onOpen: (id: string) => void;
  onHover: (item: MeetingItem) => void;
  onDelete: (item: MeetingItem) => void;
}) {
  const folder = folders.find((f) => f.id === item.folder_id);
  const stage = item.status === 'recording' ? null : stageLabel(item);
  const copy = async () => {
    try {
      await api.notetaker.copy(item.id, 'markdown');
      toast.success('Note copied as Markdown');
    } catch (e) {
      toast.error('Nothing copied', { description: errorMessage(e) });
    }
  };
  return (
    <div className="group relative flex h-[52px] items-center gap-3 px-4 transition-colors hover:bg-surface/70 focus-within:bg-surface/70 has-[[data-state=open]]:bg-surface/70" onMouseEnter={() => onHover(item)} onFocus={() => onHover(item)}>
      <span className="flex w-[18px] shrink-0 justify-center">
        <RowIcon item={item} />
      </span>
      <button type="button" onClick={() => onOpen(item.id)} className="min-w-0 flex-1 truncate text-left text-[15px] font-medium text-ink outline-none after:absolute after:inset-0 focus-visible:underline">
        <span className={cn(!item.title.trim() && 'text-ink-muted')}>{noteTitle(item)}</span>
      </button>
      <div className="relative z-[1] flex shrink-0 items-center gap-1.5">
        {showFolder && folder ? (
          <FolderPicker noteId={item.id} folderId={item.folder_id} folders={folders} align="end">
            <button type="button" aria-label={`Folder: ${folder.name}. Change`} className="hidden h-7 max-w-[160px] items-center gap-1.5 rounded-full px-2 text-[13px] text-ink-muted transition-colors hover:bg-surface-strong hover:text-ink sm:inline-flex">
              <Folder className="size-[14px] shrink-0" strokeWidth={1.8} />
              <span className="truncate">{folder.name}</span>
            </button>
          </FolderPicker>
        ) : (
          showFolder && (
            <FolderPicker noteId={item.id} folderId={null} folders={folders} align="end">
              <button
                type="button"
                className="hidden h-7 items-center gap-1.5 rounded-full border border-dashed border-border-strong px-2.5 text-[13px] font-medium text-ink-muted opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-surface-strong hover:text-ink focus-visible:opacity-100 group-hover:opacity-100 data-[state=open]:opacity-100 sm:inline-flex"
              >
                <FolderPlus className="size-[14px]" strokeWidth={1.8} />
                Add to folder
              </button>
            </FolderPicker>
          )
        )}
        <span className={cn('min-w-[58px] text-right text-[13px] tabular-nums', item.status === 'recording' ? 'font-medium text-live-ink' : 'text-ink-muted')}>
          {item.status === 'recording' ? <LiveTimer /> : stage ? <span>{stage.split(' ').slice(0, 1)}…</span> : timeLabel(item.created_at)}
        </span>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              aria-label={`Actions for ${noteTitle(item)}`}
              className="flex size-7 items-center justify-center rounded-lg text-ink-muted opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-surface-strong hover:text-ink focus-visible:opacity-100 group-hover:opacity-100 data-[state=open]:bg-surface-strong data-[state=open]:opacity-100"
            >
              <MoreHorizontal className="size-4" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {inTauri && (
              <DropdownMenuItem onSelect={() => void api.notetaker.openNotepad(item.id)}>
                <PanelRightOpen /> Open in Notepad window
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onSelect={() => void copy()}>
              <FileText /> Copy as Markdown
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem destructive onSelect={() => onDelete(item)}>
              <Trash2 /> Delete note
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>
  );
});

function PreviewPanel({ item, folders }: { item: MeetingItem | null; folders: MeetingFolder[] }) {
  const folder = folders.find((f) => f.id === item?.folder_id);
  return (
    <aside className="hidden w-[320px] shrink-0 border-l border-border px-7 pt-[104px] min-[1180px]:block" aria-label="Note preview">
      <AnimatePresence mode="wait" initial={false}>
        {item && (
          <motion.div key={item.id} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={transition.fast}>
            <h2 className="line-clamp-3 text-balance font-display text-[24px] leading-[1.2]">{noteTitle(item)}</h2>
            <p className="mt-2 text-[13px] text-ink-muted">
              {fullDate(item.created_at)}
              {item.recorded_ms > 0 && item.status !== 'recording' ? `, ${durationLabel(item.recorded_ms)}` : ''}
            </p>
            {folder && (
              <p className="mt-1 flex items-center gap-1.5 text-[13px] text-ink-muted">
                <Folder className="size-[14px]" strokeWidth={1.8} /> {folder.name}
              </p>
            )}
            <h3 className="mt-7 text-xs font-medium uppercase tracking-[0.08em] text-ink-muted">Overview</h3>
            <p className="mt-2 line-clamp-[12] text-[14px] leading-[22px] text-ink/85">
              {item.status === 'recording'
                ? 'This meeting is being recorded. A summary is written when it ends.'
                : (item.preview ?? (stageLabel(item) ? `${stageLabel(item)}…` : item.segments > 0 ? 'No summary was written for this note. Open it to generate one.' : 'Nothing was said in this recording.'))}
            </p>
          </motion.div>
        )}
      </AnimatePresence>
    </aside>
  );
}

/** Find a note by anything said or written in it. */
function SearchPalette({ open, onOpenChange, folders, onPick }: { open: boolean; onOpenChange: (v: boolean) => void; folders: MeetingFolder[]; onPick: (id: string) => void }) {
  const [text, setText] = useState('');
  const [scope, setScope] = useState<string | null>(null);
  const [rows, setRows] = useState<MeetingItem[] | null>(null);
  const query = useDebounced(text.trim(), 160);
  const today = useToday();
  useEffect(() => {
    if (!open) return;
    setText('');
    setScope(null);
  }, [open]);
  useEffect(() => {
    if (!open) return;
    let active = true;
    setRows(null);
    api.notetaker
      .list({ search: query || undefined, folder_id: scope ?? undefined, limit: query ? 30 : 8 })
      .then((r) => active && setRows(r))
      .catch(() => active && setRows([]));
    return () => {
      active = false;
    };
  }, [open, query, scope]);

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/20 backdrop-blur-[3px] data-[state=open]:animate-fade-in data-[state=closed]:animate-fade-out dark:bg-black/45" />
        <DialogPrimitive.Content
          aria-describedby={undefined}
          className="fixed left-1/2 top-[14vh] z-50 w-[min(600px,calc(100vw-32px))] -translate-x-1/2 overflow-hidden rounded-2xl bg-card shadow-dialog outline-none data-[state=open]:animate-fade-in data-[state=closed]:animate-fade-out"
        >
          <DialogPrimitive.Title className="sr-only">Search notes</DialogPrimitive.Title>
          <Command shouldFilter={false} loop>
            <div className="flex h-[52px] items-center gap-3 border-b border-border px-4">
              <Search className="size-[18px] shrink-0 text-ink-faint" strokeWidth={1.8} />
              <input
                autoFocus
                value={text}
                onChange={(e) => setText(e.target.value)}
                placeholder="Search titles, transcripts and summaries"
                aria-label="Search notes"
                className="h-full min-w-0 flex-1 bg-transparent text-[16px] outline-none placeholder:text-ink-faint"
              />
              <kbd className="hidden rounded-md border border-border px-1.5 py-0.5 text-2xs text-ink-faint sm:block">Esc</kbd>
            </div>
            {folders.length > 0 && (
              <div className="flex gap-1.5 overflow-x-auto px-4 pt-3 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden" role="radiogroup" aria-label="Search in">
                {[{ id: null as string | null, name: 'All notes' }, ...folders].map((f) => (
                  <button
                    key={f.id ?? 'all'}
                    type="button"
                    role="radio"
                    aria-checked={scope === f.id}
                    onClick={() => setScope(f.id)}
                    className={cn('h-7 shrink-0 rounded-full px-3 text-[13px] font-medium transition-colors', scope === f.id ? 'bg-ink text-panel' : 'bg-surface text-ink-muted hover:bg-surface-strong hover:text-ink')}
                  >
                    {f.name}
                  </button>
                ))}
              </div>
            )}
            <CommandList className="max-h-[min(420px,50vh)] p-2">
              <div className="px-2.5 pb-1.5 pt-2 text-xs font-medium uppercase tracking-[0.08em] text-ink-muted">{query ? 'Results' : 'Recent notes'}</div>
              {rows === null ? (
                <div className="flex justify-center py-8">
                  <Spinner />
                </div>
              ) : rows.length === 0 ? (
                <div className="px-2.5 py-8 text-center text-[14px] text-ink-muted">{query ? `Nothing found for “${query}”.` : 'No notes yet.'}</div>
              ) : (
                rows.map((r) => (
                  <CommandItem
                    key={r.id}
                    value={r.id}
                    onSelect={() => {
                      onOpenChange(false);
                      onPick(r.id);
                    }}
                    className="items-start gap-3 py-2.5"
                  >
                    <FileText className="mt-0.5 size-[18px] shrink-0 text-ink-muted" strokeWidth={1.6} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[15px] font-medium">{noteTitle(r)}</span>
                      {r.preview && <span className="mt-0.5 line-clamp-2 text-[13px] leading-[18px] text-ink-muted">{r.preview}</span>}
                    </span>
                    <span className="shrink-0 pt-0.5 text-xs text-ink-muted">{dayLabel(r.created_at, today)}</span>
                  </CommandItem>
                ))
              )}
            </CommandList>
          </Command>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

function FolderName({ initial, label, onSubmit, onCancel }: { initial: string; label: string; onSubmit: (name: string) => void; onCancel: () => void }) {
  const [name, setName] = useState(initial);
  return (
    <form
      className="flex min-w-0 flex-1 items-center gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (name.trim()) onSubmit(name.trim());
      }}
    >
      <input
        autoFocus
        value={name}
        maxLength={60}
        aria-label={label}
        placeholder="Folder name"
        autoComplete="off"
        onChange={(e) => setName(e.target.value)}
        onFocus={(e) => e.currentTarget.select()}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.stopPropagation();
            onCancel();
          }
        }}
        className="h-8 min-w-0 flex-1 rounded-lg border border-border-strong bg-card px-2.5 text-[15px] outline-none placeholder:text-ink-faint focus:border-ink/40"
      />
      <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>
        Save
      </Button>
      <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
        Cancel
      </Button>
    </form>
  );
}

function FoldersTab({ folders, onOpen }: { folders: MeetingFolder[]; onOpen: (id: string) => void }) {
  const [editing, setEditing] = useState<string | null>(null);
  const [removing, setRemoving] = useState<MeetingFolder | null>(null);
  const run = async (work: () => Promise<unknown>, failed: string) => {
    try {
      await work();
    } catch (e) {
      toast.error(failed, { description: errorMessage(e) });
    }
  };
  return (
    <>
      <div className="mt-6 divide-y divide-border overflow-hidden rounded-2xl border border-border bg-panel">
        {folders.map((f) => (
          <div key={f.id} className="group relative flex h-[52px] items-center gap-3 px-4 transition-colors hover:bg-surface/70 focus-within:bg-surface/70 has-[[data-state=open]]:bg-surface/70">
            <Folder className="size-[18px] shrink-0 text-ink-muted" strokeWidth={1.6} />
            {editing === f.id ? (
              <FolderName
                initial={f.name}
                label={`Rename ${f.name}`}
                onCancel={() => setEditing(null)}
                onSubmit={(name) => {
                  setEditing(null);
                  if (name !== f.name) void run(() => api.notetaker.renameFolder(f.id, name), 'Folder not renamed');
                }}
              />
            ) : (
              <>
                <button type="button" onClick={() => onOpen(f.id)} className="min-w-0 flex-1 truncate text-left text-[15px] font-medium outline-none after:absolute after:inset-0 focus-visible:underline">
                  {f.name}
                </button>
                <span className="relative z-[1] text-[13px] tabular-nums text-ink-muted">
                  {f.notes} {f.notes === 1 ? 'note' : 'notes'}
                </span>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <button
                      type="button"
                      aria-label={`Actions for ${f.name}`}
                      className="relative z-[1] flex size-7 items-center justify-center rounded-lg text-ink-muted opacity-0 transition-[opacity,background-color,color] duration-150 hover:bg-surface-strong hover:text-ink focus-visible:opacity-100 group-hover:opacity-100 data-[state=open]:bg-surface-strong data-[state=open]:opacity-100"
                    >
                      <MoreHorizontal className="size-4" />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem onSelect={() => setEditing(f.id)}>
                      <PencilLine /> Rename
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem destructive onSelect={() => setRemoving(f)}>
                      <Trash2 /> Delete folder
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </>
            )}
          </div>
        ))}
        <div className="flex h-[52px] items-center gap-3 px-4">
          {editing === 'new' ? (
            <>
              <FolderPlus className="size-[18px] shrink-0 text-ink-muted" strokeWidth={1.6} />
              <FolderName
                initial=""
                label="New folder name"
                onCancel={() => setEditing(null)}
                onSubmit={(name) => {
                  setEditing(null);
                  void run(() => api.notetaker.createFolder(name), 'Folder not created');
                }}
              />
            </>
          ) : (
            <button type="button" onClick={() => setEditing('new')} className="-mx-2 flex h-9 items-center gap-3 rounded-lg px-2 text-[15px] font-medium text-ink-muted transition-colors hover:bg-surface-strong hover:text-ink">
              <Plus className="size-[18px]" strokeWidth={1.8} /> New folder
            </button>
          )}
        </div>
      </div>
      {folders.length === 0 && editing !== 'new' && <p className="mt-4 text-[14px] text-ink-muted">Folders keep related meetings together, for example one per client or project.</p>}
      <AlertDialog open={removing !== null} onOpenChange={(open) => !open && setRemoving(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete “{removing?.name}”?</AlertDialogTitle>
          <AlertDialogDescription>
            {removing?.notes ? `Its ${removing.notes} ${removing.notes === 1 ? 'note is' : 'notes are'} kept and simply leave the folder.` : 'The folder is empty, so nothing else changes.'}
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              destructive
              onClick={() => {
                const target = removing;
                setRemoving(null);
                if (target) void run(() => api.notetaker.deleteFolder(target.id), 'Folder not deleted');
              }}
            >
              Delete folder
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

export type NoteRequest = { id: string | null; seq: number };

export function NotetakerPage({ request, onOpenSettings }: { request: NoteRequest | null; onOpenSettings: () => void }) {
  const [open, setOpen] = useState<string | null>(null);
  const [tab, setTab] = useState<'notes' | 'folders'>('notes');
  const [folderId, setFolderId] = useState<string | null>(null);
  const [hovered, setHovered] = useState<MeetingItem | null>(null);
  const [searching, setSearching] = useState(false);
  const [chatOpen, setChatOpen] = useState(false);
  const [removing, setRemoving] = useState<MeetingItem | null>(null);
  const [starting, setStarting] = useState(false);
  const { folders } = useFolders();
  const notes = useNotes(tab === 'folders' ? folderId : null);
  const chat = useChat(null);
  const live = useLive();
  const today = useToday();
  const scroll = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);

  // Another window, the sidebar card or the tray asked for a note (or the list).
  useEffect(() => {
    if (request) setOpen(request.id);
  }, [request]);

  const items = notes.items;
  const groups = useMemo(() => {
    const out: { key: string; label: string; items: MeetingItem[] }[] = [];
    for (const it of items ?? []) {
      const key = dayKey(it.created_at);
      const last = out[out.length - 1];
      if (last?.key === key) last.items.push(it);
      else out.push({ key, label: dayLabel(it.created_at, today), items: [it] });
    }
    return out;
  }, [items, today]);

  const openNote = useCallback((id: string) => {
    scroll.current = scroller.current?.scrollTop ?? 0;
    setOpen(id);
  }, []);
  const back = useCallback(() => setOpen(null), []);
  // Coming back to the list lands where the user left it.
  useEffect(() => {
    if (open === null && scroller.current) scroller.current.scrollTop = scroll.current;
  }, [open]);

  const start = useCallback(async () => {
    if (starting) return;
    if (live) {
      if (inTauri) void api.notetaker.openNotepad(live.meeting_id);
      else openNote(live.meeting_id);
      return;
    }
    setStarting(true);
    try {
      const id = await api.notetaker.start();
      await refreshLive();
      // The app opens the Notepad window; a plain browser shows the note in place.
      if (!inTauri) openNote(id);
    } catch (e) {
      toast.error('Could not start the Notetaker', { description: errorMessage(e) });
    } finally {
      setStarting(false);
    }
  }, [starting, live, openNote]);

  useEffect(() => {
    if (open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.shiftKey || !(e.ctrlKey || e.metaKey)) return;
      if (document.querySelector('[role="dialog"],[role="alertdialog"]')) return;
      const key = e.key.toLowerCase();
      if (key === 'k' || key === 'f') {
        e.preventDefault();
        setSearching(true);
      }
      if (key === 'n') {
        e.preventDefault();
        void start();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, start]);

  const remove = async () => {
    const target = removing;
    setRemoving(null);
    if (!target) return;
    try {
      await api.notetaker.remove(target.id);
      setHovered((h) => (h?.id === target.id ? null : h));
    } catch (e) {
      toast.error('Note not deleted', { description: errorMessage(e) });
    }
  };

  if (open) {
    const index = items?.findIndex((i) => i.id === open) ?? -1;
    const prev = index > 0 ? items![index - 1].id : null;
    const next = index >= 0 && items && index < items.length - 1 ? items[index + 1].id : null;
    return (
      <NoteView
        key={open}
        id={open}
        variant="page"
        onBack={back}
        onGone={back}
        onPrev={prev ? () => setOpen(prev) : undefined}
        onNext={next ? () => setOpen(next) : undefined}
        onPopOut={inTauri ? () => void api.notetaker.openNotepad(open) : undefined}
        onOpenSettings={onOpenSettings}
      />
    );
  }

  const folder = folders.find((f) => f.id === folderId);
  const inFolder = tab === 'folders' && !!folder;
  const listing = tab === 'notes' || inFolder;
  const preview = hovered && items?.some((i) => i.id === hovered.id) ? (items.find((i) => i.id === hovered.id) ?? null) : (items?.[0] ?? null);

  return (
    <div className="flex h-full min-h-0">
      <div className="relative flex min-w-0 flex-1 flex-col">
        <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto px-4 pb-36 pt-6 md:px-10 md:pt-12">
          <div className="mx-auto max-w-[820px]">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-3">
              <h1 className="min-w-0 flex-1 font-display text-[36px] leading-[1.15] tracking-[-0.01em]">Notetaker</h1>
              <Tooltip content="Notetaker settings">
                <IconButton label="Notetaker settings" onClick={onOpenSettings}>
                  <Settings2 strokeWidth={1.8} />
                </IconButton>
              </Tooltip>
              <Button variant="secondary" className="rounded-full" onClick={() => setSearching(true)}>
                <Search /> Search
              </Button>
              <Tooltip content={live ? 'Open the meeting being recorded' : 'Open the Notepad and start recording (Ctrl N)'}>
                <Button variant="primary" className="rounded-full px-5" disabled={starting} onClick={() => void start()}>
                  {starting ? <Spinner className="text-panel" /> : live ? <LiveBars className="h-3.5" /> : null}
                  {live ? 'Recording' : 'Start Notetaker'}
                </Button>
              </Tooltip>
            </div>

            <UnderlineTabs
              label="Notes"
              tabs={[
                { id: 'notes', label: 'Past notes' },
                { id: 'folders', label: 'Folders', count: folders.length || undefined },
              ]}
              value={tab}
              onChange={(v) => {
                setTab(v);
                setFolderId(null);
              }}
            />

            {inFolder && (
              <div className="mt-5 flex items-center gap-2">
                <IconButton label="All folders" onClick={() => setFolderId(null)}>
                  <ArrowLeft strokeWidth={1.8} />
                </IconButton>
                <Folder className="size-[18px] text-ink-muted" strokeWidth={1.6} />
                <h2 className="min-w-0 truncate text-[17px] font-semibold">{folder.name}</h2>
              </div>
            )}

            {tab === 'folders' && !inFolder && <FoldersTab folders={folders} onOpen={setFolderId} />}

            {listing &&
              (notes.error ? (
                <div role="alert" className="mt-6 rounded-xl border border-border p-4">
                  <p className="text-sm font-medium">Could not load your notes</p>
                  <p className="mt-1 break-words text-sm text-ink-muted">{notes.error}</p>
                  <button type="button" className="mt-2 text-sm font-semibold underline" onClick={() => void notes.reload()}>
                    Retry
                  </button>
                </div>
              ) : items === null ? (
                <div className="flex justify-center py-16">
                  <Spinner />
                </div>
              ) : items.length === 0 ? (
                <div className="mt-6 flex flex-col items-center rounded-2xl border border-dashed border-border px-6 py-14 text-center">
                  <div className="text-[15px] font-medium">{inFolder ? 'This folder is empty' : 'No notes yet'}</div>
                  <div className="mt-1 max-w-[440px] text-pretty text-[14px] leading-5 text-ink-muted">
                    {inFolder
                      ? 'Move a note here from the list of past notes, or from the chip under its title.'
                      : 'Start the Notetaker when a meeting begins. It records your microphone and the computer’s sound, writes the transcript, and summarizes it when you stop.'}
                  </div>
                  {!inFolder && (
                    <Button variant="primary" className="mt-5 rounded-full px-5" disabled={starting} onClick={() => void start()}>
                      Start Notetaker
                    </Button>
                  )}
                </div>
              ) : (
                <>
                  {groups.map((g) => (
                    <section key={g.key} className="mt-7" aria-label={g.label}>
                      <h2 className="mb-3 text-xs font-medium uppercase tracking-[0.08em] text-ink-muted">{g.label}</h2>
                      <div className="divide-y divide-border overflow-hidden rounded-2xl border border-border bg-panel">
                        {g.items.map((it) => (
                          <NoteRow key={it.id} item={it} folders={folders} showFolder={!inFolder} onOpen={openNote} onHover={setHovered} onDelete={setRemoving} />
                        ))}
                      </div>
                    </section>
                  ))}
                  {notes.more && (
                    <div className="flex justify-center pt-6">
                      <Button variant="secondary" onClick={notes.loadMore}>
                        Show older notes
                      </Button>
                    </div>
                  )}
                </>
              ))}
          </div>
        </div>

        {/* Ask across all notes: a bar that floats over the list, and a thread that covers it. */}
        <AnimatePresence initial={false}>
          {chatOpen && (
            <motion.div key="chat" initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: 12 }} transition={transition.base} className="absolute inset-0 z-10 bg-panel px-4 pb-28 pt-6 md:px-10 md:pt-10">
              <div className="mx-auto h-full max-w-[720px]">
                <ChatThread
                  chat={chat}
                  meetingId={null}
                  title="Ask about your meetings"
                  onClose={() => setChatOpen(false)}
                  empty="Ask about anything across your notes: what was decided, what you promised, or what a client said. Answers use the summaries and transcripts stored on this computer."
                />
              </div>
            </motion.div>
          )}
        </AnimatePresence>
        <div className="pointer-events-none absolute inset-x-0 bottom-0 z-20 bg-gradient-to-t from-panel from-60% to-transparent px-4 pb-5 pt-10 md:px-10">
          <div className="pointer-events-auto mx-auto max-w-[720px]">
            {chatOpen && chat.messages.length === 0 && <AskChips chat={chat} chips={HUB_CHIPS} className="mb-2" />}
            <div className="flex items-end gap-2">
              <AskBar chat={chat} placeholder="Ask anything about your meetings" onAsked={() => setChatOpen(true)} className="shadow-menu" />
              {!chatOpen && chat.messages.length > 0 && (
                <Tooltip content="Open the chat" side="top">
                  <button type="button" aria-label="Open the chat" onClick={() => setChatOpen(true)} className="flex size-11 shrink-0 items-center justify-center rounded-full border border-border bg-card text-ink-muted shadow-menu transition-colors hover:border-border-strong hover:text-ink">
                    <MessageSquare className="size-[18px]" strokeWidth={1.8} />
                  </button>
                </Tooltip>
              )}
            </div>
          </div>
        </div>
      </div>

      {listing && !chatOpen && items && items.length > 0 && <PreviewPanel item={preview} folders={folders} />}

      <SearchPalette open={searching} onOpenChange={setSearching} folders={folders} onPick={openNote} />
      <AlertDialog open={removing !== null} onOpenChange={(o) => !o && setRemoving(null)}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete “{removing ? noteTitle(removing) : ''}”?</AlertDialogTitle>
          <AlertDialogDescription>
            The note, its transcript{removing?.has_audio ? ', its recording' : ''} and its chat are permanently deleted from this computer. This cannot be undone.
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction destructive onClick={() => void remove()}>
              Delete note
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

/** Sidebar card shown while a meeting records: title, live bars, timer. Opens the meeting. */
export function LiveCard({ onOpen }: { onOpen: (id: string) => void }) {
  const live = useLive();
  const [title, setTitle] = useState('');
  const id = live?.meeting_id ?? null;
  useEffect(() => {
    if (!id) return;
    let active = true;
    const load = () =>
      api.notetaker
        .get(id)
        .then((n) => active && setTitle(n.title))
        .catch(() => {});
    load();
    const un = onMeetingChange((changed) => changed === id && load());
    return () => {
      active = false;
      void un.then((f) => f());
    };
  }, [id]);
  if (!live) return null;
  return (
    <button
      type="button"
      onClick={() => onOpen(live.meeting_id)}
      aria-label="Open the meeting being recorded"
      className="mb-2 flex w-full items-center gap-2.5 rounded-xl border border-border bg-panel px-3 py-2.5 text-left transition-colors hover:border-border-strong hover:bg-surface max-md:justify-center max-md:px-0"
    >
      <LiveBars className="h-4 shrink-0" />
      <span className="min-w-0 flex-1 max-md:hidden">
        <span className="block truncate text-[14px] font-semibold leading-5">{title.trim() || 'New note'}</span>
        <span className="block text-xs leading-4 text-ink-muted">
          Recording <LiveTimer />
        </span>
      </span>
    </button>
  );
}

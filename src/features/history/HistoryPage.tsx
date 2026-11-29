import { navigateChoice } from '@/lib/choice-navigation';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AudioLines, Search, X } from 'lucide-react';
import { api, errorMessage, onDictationShortcut, onHistoryChange, type HistoryFilter, type HistoryItem, type HomeStats as HomeStatsData } from '@/lib/api';
import { Keycaps } from '@/features/settings/ShortcutField';
import { Spinner } from '@/components/ui/misc';
import { cn } from '@/lib/utils';
import { useToday } from '@/lib/useToday';
import { HistoryActionsProvider } from './actions';
import { dayKey, dayLabel } from './format';
import { HistoryDetailDialog } from './HistoryDetailDialog';
import { HistoryRow } from './HistoryRow';
import { PlayerProvider } from './player';
import { DraftCard } from './DraftCard';

const PAGE = 60;

const FILTERS: { id: HistoryFilter; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: 'needs_attention', label: 'Needs attention' },
  { id: 'with_audio', label: 'With recording' },
];

function greeting() {
  const h = new Date().getHours();
  return h < 12 ? 'Good morning' : h < 18 ? 'Good afternoon' : 'Good evening';
}

function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setV(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return v;
}

const compact = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 });

/** Total words, speed, and day streak (as on Wispr Flow's home), from the same local metrics
 * as Insights. Opens Insights on click. */
function HomeStats({ today, onOpen }: { today: number; onOpen?: () => void }) {
  const [data, setData] = useState<HomeStatsData | null>(null);
  useEffect(() => {
    const load = () =>
      api
        .homeStats(new Date().getTimezoneOffset())
        .then(setData)
        .catch(() => {});
    load();
    const un = onHistoryChange(load);
    return () => {
      un.then((f) => f());
    };
    // A new day can end a streak, so reload when the date changes.
  }, [today]);
  const words = data?.total_words ?? 0;
  const stats = [
    { value: words < 100_000 ? words.toLocaleString('en-US') : compact.format(words), label: 'total words' },
    { value: data?.words_per_minute ? String(Math.round(data.words_per_minute)) : '0', label: 'wpm' },
    { value: String(data?.current_streak ?? 0), label: 'day streak' },
  ];
  return (
    <button
      type="button"
      onClick={onOpen}
      title="Open insights"
      className="flex shrink-0 flex-col justify-center gap-4 whitespace-nowrap rounded-2xl bg-surface py-5 pl-6 pr-8 text-left transition-colors hover:bg-surface-strong"
    >
      <span className="sr-only">Open insights</span>
      {stats.map(({ value, label }) => (
        <div key={label} className="flex items-baseline gap-2">
          <span className="font-display text-[28px] leading-7 tracking-[-0.04em] tabular-nums text-ink">{data ? value : '–'}</span>
          <span className="text-[16px] leading-5 text-ink-muted">{label}</span>
        </div>
      ))}
    </button>
  );
}

function DictateCard() {
  const [hotkey, setHotkey] = useState('');
  useEffect(() => {
    let current = true;
    let changed = false;
    const un = onDictationShortcut((combo) => { changed = true; if (current) setHotkey(combo); });
    void un.then(() => api.getHotkey()).then((combo) => { if (current && !changed) setHotkey(combo); }).catch(() => {});
    return () => { current = false; void un.then((off) => off()); };
  }, []);
  return (
    <div className="flex min-w-0 flex-1 items-center gap-5 rounded-2xl bg-surface p-6 max-[420px]:flex-col max-[420px]:items-start max-[420px]:gap-3 max-[420px]:p-4">
      <div className="flex size-12 shrink-0 items-center justify-center rounded-xl bg-ink text-panel">
        <AudioLines className="size-6" strokeWidth={2} />
      </div>
      <div className="min-w-0 flex-1">
        <div className="text-[17px] font-semibold">Dictate anywhere</div>
        <div className="mt-1 flex flex-wrap items-center gap-2 text-[14px] text-ink-muted">
          Press {hotkey ? <Keycaps combo={hotkey} /> : 'your shortcut'} in any app, speak, then press it again.
        </div>
      </div>
    </div>
  );
}

function Toolbar({
  filter,
  onFilter,
  search,
  onSearch,
}: {
  filter: HistoryFilter;
  onFilter: (f: HistoryFilter) => void;
  search: string;
  onSearch: (s: string) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="mt-9 flex flex-wrap items-center gap-3">
      <div className="flex flex-wrap items-center gap-1" role="radiogroup" aria-label="Filter history">
        {FILTERS.map((f) => (
          <button
            key={f.id}
            type="button"
            role="radio"
            tabIndex={filter === f.id ? 0 : -1}
            onKeyDown={navigateChoice}
            aria-checked={filter === f.id}
            onClick={() => onFilter(f.id)}
            className={cn(
              'h-8 rounded-full px-3.5 text-[13px] font-medium transition-colors',
              filter === f.id ? 'bg-ink text-panel' : 'text-ink-muted hover:bg-surface-strong hover:text-ink',
            )}
          >
            {f.label}
          </button>
        ))}
      </div>
      <div className="flex-1" />
      <label className="relative flex h-8 w-[240px] max-w-full items-center rounded-full bg-surface px-3 transition-colors focus-within:bg-surface-strong">
        <Search className="size-[15px] shrink-0 text-ink-muted" strokeWidth={1.8} />
        <input
          ref={input}
          value={search}
          onChange={(e) => onSearch(e.target.value)}
          onKeyDown={(e) => e.key === 'Escape' && onSearch('')}
          placeholder="Search transcripts"
          aria-label="Search transcripts"
          className="ml-2 min-w-0 flex-1 bg-transparent text-[13px] text-ink outline-none placeholder:text-ink-muted"
        />
        {search && (
          <button
            type="button"
            aria-label="Clear search"
            onClick={() => {
              onSearch('');
              input.current?.focus();
            }}
            className="-mr-1 flex size-6 items-center justify-center rounded-full text-ink-muted hover:text-ink"
          >
            <X className="size-3.5" />
          </button>
        )}
      </label>
    </div>
  );
}

function EmptyState({ filtered }: { filtered: boolean }) {
  return (
    <div className="mt-6 rounded-2xl border border-dashed border-border px-6 py-14 text-center">
      <div className="text-[15px] font-medium text-ink">{filtered ? 'Nothing matches' : 'No dictations yet'}</div>
      <div className="mt-1 text-[14px] text-ink-muted">{filtered ? 'Try a different search or filter.' : 'Your transcripts will appear here.'}</div>
    </div>
  );
}

export function HistoryPage({ onOpenInsights }: { onOpenInsights?: () => void }) {
  const [items, setItems] = useState<HistoryItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [more, setMore] = useState(false);
  const [filter, setFilter] = useState<HistoryFilter>('all');
  const [search, setSearch] = useState('');
  const [open, setOpen] = useState<string | null>(null);
  const [openCorrection, setOpenCorrection] = useState(false);
  const correctionTrigger = useRef<HTMLElement | null>(null);
  const openDetail = useCallback((id: string, trigger?: HTMLButtonElement) => {
    correctionTrigger.current = trigger ?? null;
    setOpenCorrection(!!trigger);
    setOpen(id);
  }, []);
  const query = useDebounced(search.trim(), 180);
  const count = useRef(PAGE);
  const sentinel = useRef<HTMLDivElement>(null);
  const generation = useRef(0);
  const pending = useRef(false);
  const [loadError, setLoadError] = useState('');
  const today = useToday();

  const reload = useCallback(async () => {
    const request = ++generation.current;
    pending.current = true;
    setLoadError('');
    const wanted = Math.max(PAGE, count.current);
    const rows: HistoryItem[] = [];
    try {
      let moreAvailable = true;
      while (rows.length < wanted && moreAvailable) {
        const limit = Math.min(180, wanted - rows.length);
        const last = rows[rows.length - 1];
        const page = await api.history.list({ search: query || undefined, filter, limit, before: last?.created_at, before_id: last?.id });
        if (generation.current !== request) return;
        rows.push(...page);
        moreAvailable = page.length === limit;
      }
      count.current = rows.length;
      setItems(rows);
      setMore(moreAvailable);
    } catch (e) {
      if (generation.current === request) setLoadError(errorMessage(e));
    } finally {
      if (generation.current === request) {
        pending.current = false;
        setLoading(false);
      }
    }
  }, [query, filter]);

  const invalidate = useCallback(() => { generation.current += 1; }, []);
  useEffect(() => {
    let active = true;
    count.current = PAGE;
    setItems([]);
    setMore(false);
    setLoading(true);
    void reload();
    const un = onHistoryChange(() => { if (active) void reload(); });
    return () => {
      active = false;
      invalidate();
      void un.then((f) => f());
    };
  }, [reload, invalidate]);

  const loadMore = useCallback(async () => {
    const last = items[items.length - 1];
    if (pending.current || loadError || !more || !last) return;
    const request = generation.current;
    pending.current = true;
    try {
      const rows = await api.history.list({ search: query || undefined, filter, before: last.created_at, before_id: last.id, limit: PAGE });
      if (generation.current !== request) return;
      setItems((prev) => [...prev, ...rows]);
      count.current = items.length + rows.length;
      setMore(rows.length === PAGE);
    } catch (e) {
      if (generation.current === request) setLoadError(errorMessage(e));
    } finally {
      if (generation.current === request) pending.current = false;
    }
  }, [more, items, query, filter, loadError]);

  useEffect(() => {
    const el = sentinel.current;
    if (!el) return;
    const io = new IntersectionObserver((entries) => entries[0]?.isIntersecting && void loadMore(), { rootMargin: '400px' });
    io.observe(el);
    return () => io.disconnect();
  }, [loadMore]);

  const groups = useMemo(() => {
    const out: { key: string; label: string; items: HistoryItem[] }[] = [];
    for (const it of items) {
      const key = dayKey(it.created_at);
      const last = out[out.length - 1];
      if (last?.key === key) last.items.push(it);
      else out.push({ key, label: dayLabel(it.created_at, today), items: [it] });
    }
    return out;
  }, [items, today]);

  const onDeleted = useCallback((id: string) => {
    setItems((prev) => prev.filter((i) => i.id !== id));
    setOpen((o) => (o === id ? null : o));
  }, []);
  const closeDetail = useCallback(() => setOpen(null), []);

  return (
    <PlayerProvider>
      <HistoryActionsProvider onDeleted={onDeleted} onCompare={openDetail}>
        <div className="mx-auto max-w-[768px]">
          <h1 className="text-2xl font-semibold tracking-[-0.01em]">{greeting()}</h1>
          <div className="mt-7 flex flex-col gap-4 md:flex-row">
            <DictateCard />
            <HomeStats today={today} onOpen={onOpenInsights} />
          </div>
          <DraftCard />
          <Toolbar filter={filter} onFilter={setFilter} search={search} onSearch={setSearch} />
          {loadError && <div role="alert" className="mt-6 rounded-xl border border-border p-4">
            <p className="text-sm font-medium">Could not load history</p>
            <p className="mt-1 break-words text-sm text-ink-muted">{loadError}</p>
            <button className="mt-2 text-sm font-semibold underline" onClick={() => void reload()}>Retry</button>
          </div>}
          {loading ? (
            <div className="flex justify-center py-16">
              <Spinner />
            </div>
          ) : groups.length === 0 ? (
            !loadError && <EmptyState filtered={filter !== 'all' || query !== ''} />
          ) : (
            groups.map((g) => (
              <section key={g.key} className="mt-7" aria-label={g.label}>
                <h2 className="mb-3 text-xs font-medium uppercase tracking-[0.08em] text-ink-muted">{g.label}</h2>
                <div className="divide-y divide-border overflow-hidden rounded-2xl border border-border bg-panel">
                  {g.items.map((it) => (
                    <HistoryRow key={it.id} item={it} onOpen={openDetail} />
                  ))}
                </div>
              </section>
            ))
          )}
          <div ref={sentinel} className="h-px" />
          {more && !loading && !loadError && (
            <div className="flex justify-center py-6">
              <Spinner />
            </div>
          )}
        </div>
        <HistoryDetailDialog id={open} openCorrection={openCorrection} onCorrectionChange={setOpenCorrection} returnFocus={correctionTrigger} onClose={closeDetail} />
      </HistoryActionsProvider>
    </PlayerProvider>
  );
}

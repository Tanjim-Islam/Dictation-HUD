import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { IS_MAC } from '@/lib/platform';
import { applyKeyStatus, readKeyStatus } from '@/lib/provider-catalog';
import {
  api,
  errorMessage,
  type HistoryDetail,
  type ProvidersOverview,
  type RetryOptions,
  type TranscriptVersion,
} from '@/lib/api';
import { Button } from '@/components/ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { languageLabel } from '@/lib/languages';
import { compareText, type DiffPart } from './compare';

function versionLabel(v: TranscriptVersion, index: number) {
  const kind =
    v.kind === 'correction'
      ? 'Correction'
      : v.kind === 'refinement'
        ? 'AI refinement'
        : v.kind === 'retry'
          ? 'Retry'
          : 'Original';
  return `#${index + 1} ${kind}${v.provider ? ` · ${v.provider} ${v.model ?? ''}` : ''}`;
}

function DiffText({ parts }: { parts: DiffPart[] }) {
  return (
    <p className="whitespace-pre-wrap break-words text-[14px] leading-6">
      {parts.map((part, i) =>
        part.changed ? (
          <mark key={i} className="rounded bg-amber-200/30 text-inherit">
            {part.text}
          </mark>
        ) : (
          <span key={i}>{part.text}</span>
        )
      )}
    </p>
  );
}

function retryDefaults(overview: ProvidersOverview, original: string, saved: string, language: string): RetryOptions | undefined {
  const provider = overview.stt.find((p) => p.id !== original && p.configured && p.models.length > 0)
    ?? overview.stt.find((p) => p.id === saved) ?? overview.stt[0];
  if (!provider) return undefined;
  const model = provider.models.find((m) => m.id === provider.default_model) ?? provider.models[0];
  return {
    provider: provider.id,
    model: model?.id ?? '',
    language: model?.languages.includes(language) ? language : (model?.languages[0] ?? 'multi'),
  };
}

export function VersionComparison({
  detail: d,
  onChanged,
  disabled,
}: {
  detail: HistoryDetail;
  onChanged: () => Promise<void>;
  disabled: boolean;
}) {
  const [overview, setOverview] = useState<ProvidersOverview | null>(null);
  const [options, setOptions] = useState<RetryOptions>({
    provider: '',
    model: '',
    language: d.language,
  });
  const [comparison, setComparison] = useState<number | null>(null);
  const [working, setWorking] = useState(false);
  const [loadError, setLoadError] = useState('');
  const [catalogLoading, setCatalogLoading] = useState(false);
  useEffect(() => {
    let alive = true;
    Promise.all([IS_MAC ? api.providerCatalog() : api.providersOverview(), api.getSettings()])
      .then(async ([o, s]) => {
        const local = o.stt.find((p) => p.id === 'local' && p.configured);
        if (local) {
          const ready = new Set((await api.localStt.models()).filter((m) => m.state === 'installed' || m.state === 'linked').map((m) => m.id));
          o = { ...o, stt: o.stt.map((p) => p === local ? { ...p, configured: ready.size > 0, models: p.models.filter((m) => ready.has(m.id)) } : p) };
        }
        if (!alive) return;
        const initial = retryDefaults(o, d.provider, s.stt_provider, d.language);
        setOverview(o);
        if (initial) setOptions(initial);
        if (IS_MAC) {
          void readKeyStatus().then((keys) => {
            if (!alive) return;
            setOverview((current) => current && applyKeyStatus(current, keys));
            const available = retryDefaults(applyKeyStatus(o, keys), d.provider, s.stt_provider, d.language);
            if (available) setOptions((previous) => previous === initial ? available : previous);
          }).catch((error) => { if (alive) setLoadError(errorMessage(error)); });
        }
      })
      .catch((e) => alive && setLoadError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [d.id, d.provider, d.language]);
  const remoteCatalog = !!overview?.stt.find((p) => p.id === options.provider)?.remote_model_setting;
  useEffect(() => {
    if (!remoteCatalog) return;
    let active = true;
    setCatalogLoading(true);
    const catalog = IS_MAC ? api.providerCatalog : api.providersOverview;
    void catalog(false).then((next) => {
      if (!active) return;
      setLoadError('');
      const provider = next.stt.find((p) => p.id === options.provider);
      if (!provider) return;
      // Keep the installed-model filter on Local when refreshing another catalog.
      setOverview((current) => {
        if (!current) return next;
        const updated = applyKeyStatus(next, current).stt.find((p) => p.id === provider.id);
        return { ...current, speech_catalog_error: next.speech_catalog_error, stt: current.stt.map(p => p.id === provider.id && updated ? updated : p) };
      });

      setOptions((previous) => {
        if (previous.provider !== provider.id || provider.models.some((m) => m.id === previous.model)) return previous;
        const model = provider.models.find((m) => m.id === provider.default_model);
        return { ...previous, model: model?.id ?? '', language: model?.languages.includes(previous.language) ? previous.language : 'multi' };
      });
    }).catch((e) => { if (active) setLoadError(errorMessage(e)); })
      .finally(() => { if (active) setCatalogLoading(false); });
    return () => { active = false; };
  }, [options.provider, remoteCatalog]);
  const selected = d.versions.find((v) => v.id === d.selected_version_id);
  const other =
    d.versions.find((v) => v.id === comparison && v.id !== selected?.id) ??
    [...d.versions].reverse().find((v) => v.id !== selected?.id);
  const [left, right] = compareText(
    selected?.final_text ?? d.final_text ?? '',
    other?.final_text ?? ''
  );
  const provider = overview?.stt.find((p) => p.id === options.provider);
  const model = provider?.models.find((m) => m.id === options.model);
  const busy = disabled || working;

  async function run(action: () => Promise<unknown>, success: string) {
    setWorking(true);
    try {
      await action();
      await onChanged();
      toast.success(success);
    } catch (e) {
      toast.error('Could not update the transcript', { description: errorMessage(e) });
    } finally {
      setWorking(false);
    }
  }

  return (
    <section className="mt-6" aria-label="Compare retries">
      <h3 className="text-sm font-semibold">Compare retries</h3>
      <p className="mt-1 text-xs leading-5 text-ink-muted">
        Try the same recording with another provider. Keep a result when you are ready. Earlier
        versions stay saved.
      </p>
      {d.audio_state === 'encoded' && (
        <div className="mt-3 space-y-2 rounded-xl border border-border p-3">
          <div className="grid gap-2 sm:grid-cols-2">
            <Select
              value={options.provider}
              onValueChange={(id) => {
                const p = overview?.stt.find((p) => p.id === id);
                const m = p?.models.find((m) => m.id === p.default_model) ?? p?.models[0];
                setOptions({
                  provider: id,
                  model: m?.id ?? '',
                  language: m?.languages.includes(options.language)
                    ? options.language
                    : (m?.languages[0] ?? 'multi'),
                });
              }}
              disabled={busy}
            >
              <SelectTrigger aria-label="Retry speech provider">
                <SelectValue placeholder="Speech provider" />
              </SelectTrigger>
              <SelectContent>
                {overview?.stt.map((p) => (
                  <SelectItem key={p.id} value={p.id} disabled={!p.configured}>
                    {p.name}
                    {!p.configured && (p.key_source === 'pending' ? ' (checking Keychain)' : ' (set up in Settings)')}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Select
              value={options.model}
              onValueChange={(id) => {
                const m = provider?.models.find((m) => m.id === id);
                setOptions({
                  ...options,
                  model: id,
                  language: m?.languages.includes(options.language)
                    ? options.language
                    : (m?.languages[0] ?? 'multi'),
                });
              }}
              disabled={busy || !provider?.models.length}
            >
              <SelectTrigger aria-label="Retry speech model" title={model?.name} className="h-auto min-h-9 py-1.5 [&>span]:whitespace-normal [&>span]:[overflow-wrap:anywhere]">
                <SelectValue placeholder="Speech model" />
              </SelectTrigger>
              <SelectContent>
                {provider?.models.map((m) => (
                  <SelectItem key={m.id} value={m.id}>
                    {m.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="flex items-center gap-2">
            <Select
              value={options.language}
              onValueChange={(language) => setOptions({ ...options, language })}
              disabled={busy || !model}
            >
              <SelectTrigger aria-label="Retry language" className="flex-1">
                <SelectValue placeholder="Language" />
              </SelectTrigger>
              <SelectContent>
                {model?.languages.map((l) => (
                  <SelectItem key={l} value={l}>
                    {languageLabel(l)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant="secondary"
              disabled={busy || !provider?.configured || !model}
              onClick={() =>
                run(
                  () => api.history.retry(d.id, options),
                  'Comparison ready. Choose the version to keep.'
                )
              }
            >
              {working ? 'Working…' : 'Try recording'}
            </Button>
          </div>
          {remoteCatalog && provider?.models.length === 0 && !overview?.speech_catalog_error && (
            <p role="status" className="text-xs text-ink-muted">{catalogLoading ? 'Loading transcription models…' : 'No transcription models are available.'}</p>
          )}
          {(loadError || (remoteCatalog && overview?.speech_catalog_error)) && (
            <p role="alert" className="text-xs text-danger">
              {loadError || overview?.speech_catalog_error}
            </p>
          )}
        </div>
      )}
      {other && (
        <>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <div className="min-w-0 rounded-xl border border-border p-3">
              <div className="mb-3 text-xs font-medium text-ink-muted">
                Kept version{selected ? ` · #${d.versions.indexOf(selected) + 1}` : ''}
              </div>
              <DiffText parts={left} />
            </div>
            <div className="min-w-0 rounded-xl border border-border p-3">
              <Select value={String(other.id)} onValueChange={(v) => setComparison(Number(v))}>
                <SelectTrigger aria-label="Comparison version" className="mb-3 h-auto min-h-8 py-1 text-xs [&>span]:whitespace-normal [&>span]:[overflow-wrap:anywhere]">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {d.versions
                    .filter((v) => v.id !== selected?.id)
                    .map((v) => (
                      <SelectItem key={v.id} value={String(v.id)}>
                        {versionLabel(v, d.versions.indexOf(v))}
                      </SelectItem>
                    ))}
                </SelectContent>
              </Select>
              <DiffText parts={right} />
              <Button
                variant="secondary"
                className="mt-3"
                disabled={busy}
                onClick={() => run(() => api.history.chooseVersion(d.id, other.id), 'Version kept')}
              >
                Keep this version
              </Button>
            </div>
          </div>
          <p className="mt-2 text-xs text-ink-muted">
            The changed passage is highlighted. Keeping a version updates History and quick paste.
          </p>
        </>
      )}
    </section>
  );
}

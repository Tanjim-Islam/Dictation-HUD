import { useEffect, useState } from 'react';
import { toast } from 'sonner';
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
  useEffect(() => {
    let alive = true;
    Promise.all([api.providersOverview(), api.getSettings()])
      .then(async ([o, s]) => {
        const local = o.stt.find((p) => p.id === 'local' && p.configured);
        if (local) {
          const ready = new Set((await api.localStt.models()).filter((m) => m.state === 'installed' || m.state === 'linked').map((m) => m.id));
          o = { ...o, stt: o.stt.map((p) => p === local ? { ...p, configured: ready.size > 0, models: p.models.filter((m) => ready.has(m.id)) } : p) };
        }
        if (!alive) return;
        setOverview(o);
        const p =
          o.stt.find((p) => p.id !== d.provider && p.configured) ??
          o.stt.find((p) => p.id === s.stt_provider) ??
          o.stt[0];
        if (p) {
          const model = p.models.find((m) => m.id === p.default_model) ?? p.models[0];
          setOptions({
            provider: p.id,
            model: model?.id ?? '',
            language: model?.languages.includes(d.language)
              ? d.language
              : (model?.languages[0] ?? 'multi'),
          });
        }
      })
      .catch((e) => alive && setLoadError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [d.id, d.provider, d.language]);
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
          <div className="grid grid-cols-2 gap-2">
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
                    {!p.configured ? ' (set up in Settings)' : ''}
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
              disabled={busy}
            >
              <SelectTrigger aria-label="Retry speech model">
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
              disabled={busy}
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
          {loadError && (
            <p role="alert" className="text-xs text-danger">
              {loadError}
            </p>
          )}
        </div>
      )}
      {other && (
        <>
          <div className="mt-3 grid grid-cols-2 gap-3">
            <div className="min-w-0 rounded-xl border border-border p-3">
              <div className="mb-3 text-xs font-medium text-ink-muted">
                Kept version{selected ? ` · #${d.versions.indexOf(selected) + 1}` : ''}
              </div>
              <DiffText parts={left} />
            </div>
            <div className="min-w-0 rounded-xl border border-border p-3">
              <Select value={String(other.id)} onValueChange={(v) => setComparison(Number(v))}>
                <SelectTrigger aria-label="Comparison version" className="mb-3 h-8 text-xs">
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

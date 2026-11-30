import { applyKeyStatus, readKeyStatus } from '@/lib/provider-catalog';
import { credentialStore, IS_MAC } from '@/lib/platform';
import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { Check, ChevronsUpDown } from 'lucide-react';
import { getVersion } from '@tauri-apps/api/app';
import { Switch } from '@/components/ui/switch';
import { Button } from '@/components/ui/button';
import { Select, SelectContent, SelectItem, SelectSeparator, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Popover, PopoverContent, PopoverTrigger, Command, CommandEmpty, CommandInput, CommandItem, CommandList } from '@/components/ui/popover';
import { Spinner } from '@/components/ui/misc';
import { api, errorMessage, onHistoryChange, type AudioDevice, type ProvidersOverview, type StorageView } from '@/lib/api';
import { bytesLabel } from '@/features/history/format';
import { languageLabel, sortLanguages } from '@/lib/languages';
import { useSettings } from './settings-context';
import { Group, GroupLabel, Hint, Row, SectionTitle } from './parts';
import { ShortcutField } from './ShortcutField';
import { KeySourceBadge, SecretField } from './SecretField';
import { ElevenLabsPool } from './ElevenLabsPool';
import { CustomConnectionFields } from './CustomConnectionFields';
import { UpdatesRow } from './UpdatesRow';
import { LocalModelPicker } from './LocalModelPicker';
import { LocalModelSelect, LocalModelsGroup, ModelsFolderRow } from './LocalSpeech';
import { useLocalStt } from './useLocalStt';
import { providerHint } from './local-llm';
import { THEME_OPTIONS } from '@/app/theme-options';
import type { Theme } from '@/lib/api';

const DEFAULT_DEVICE = '__default__';

function useProviders(speechProvider?: string) {
  const [overview, setOverview] = useState<ProvidersOverview | null>(null);
  const [fetching, setFetching] = useState(false);
  const request = useRef(0);
  const reload = useCallback(async (force = false) => {
    const id = ++request.current;
    setFetching(true);
    try {
      const catalog = IS_MAC ? api.providerCatalog : api.providersOverview;
      let current = await catalog();
      if (id !== request.current) return;
      setOverview(current);
      if (current.stt.find((provider) => provider.id === speechProvider)?.remote_model_setting) {
        current = await catalog(force);
        if (id !== request.current) return;
        setOverview(current);
      }
      if (IS_MAC) {
        void readKeyStatus().then((keys) => {
          if (request.current !== id) return;
          setOverview(applyKeyStatus(current, keys));
        }).catch((e) => {
          if (id === request.current) toast.error('Could not read provider key status', { description: errorMessage(e) });
        });
      }
    } catch (e) {
      if (id === request.current) toast.error('Could not load providers', { description: errorMessage(e) });
    } finally {
      if (id === request.current) setFetching(false);
    }
  }, [speechProvider]);
  useEffect(() => {
    const generation = request;
    void reload();
    return () => { ++generation.current; };
  }, [reload]);
  return { overview, reload, fetching };
}

export function GeneralSection() {
  const { settings, update } = useSettings();
  if (!settings) return <Spinner />;
  return (
    <>
      <SectionTitle>General</SectionTitle>
      <Group>
        <Row title="Dictation shortcut" description="Press once to start, press again to finish." control={<ShortcutField />} />
        <Row title="Paste last dictation" description="Paste the version you kept in History." control={<ShortcutField action="paste_last" />} />
        <Row title="Paste before AI" description="Paste the last dictation with formatting, before AI refinement." control={<ShortcutField action="paste_before_ai" />} />
        <Row
          title="Paste automatically"
          description="Insert the transcript into the app you were using. When off, it is only copied to the clipboard."
          control={<Switch aria-label="Paste automatically" checked={settings.auto_paste} onCheckedChange={(v) => update({ auto_paste: v })} />}
        />
        <Row
          title="Smart pasting"
          description="Match nearby spaces, sentence starts, and punctuation. Cursor text stays on this device. Code editors and unreadable fields keep the original text."
          control={<Switch aria-label="Smart pasting" checked={settings.smart_paste} onCheckedChange={(v) => update({ smart_paste: v })} />}
        />
        <Row
          title="Smart formatting"
          description="Tidy spacing, capitalize “I” and new sentences after spoken commands like “new line”. Words and punctuation from the speech provider are otherwise kept."
          control={<Switch aria-label="Smart formatting" checked={settings.smart_formatting} onCheckedChange={(v) => update({ smart_formatting: v })} />}
        />
      </Group>
      <GroupLabel>App</GroupLabel>
      <Group>
        <Row
          title="Theme"
          control={
            <Select value={settings.theme} onValueChange={(v) => update({ theme: v as Theme })}>
              <SelectTrigger className="w-[150px]" aria-label="Theme">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                {THEME_OPTIONS.map(({ id, label, icon: Icon }) => (
                  <SelectItem key={id} value={id}>
                    <span className="flex items-center gap-2">
                      <Icon className="size-3.5 text-ink-muted" />
                      {label}
                    </span>
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        />
        <Row
          title="Launch at login"
          description="Starts quietly in the system tray."
          control={
            <Switch
              aria-label="Launch at login"
              checked={settings.autostart}
              onCheckedChange={async (v) => {
                try {
                  await api.setAutostart(v);
                  await update({});
                } catch (e) {
                  toast.error('Could not change launch at login', { description: errorMessage(e) });
                }
              }}
            />
          }
        />
      </Group>
    </>
  );
}

export function AudioSection() {
  const { settings, update } = useSettings();
  const [devices, setDevices] = useState<AudioDevice[] | null>(null);

  useEffect(() => {
    api.audioDevices().then(setDevices).catch(() => setDevices([]));
  }, []);

  if (!settings) return <Spinner />;
  const selected = settings.input_device ?? DEFAULT_DEVICE;
  const missing = settings.input_device && devices && !devices.some((d) => d.id === settings.input_device);
  const defaultName = devices?.find((d) => d.is_default)?.name;

  return (
    <>
      <SectionTitle>Audio</SectionTitle>
      <Group>
        <Row title="Microphone" description="Used for the next dictation." control={null}>
          <Select value={selected} onValueChange={(v) => update({ input_device: v === DEFAULT_DEVICE ? '' : v })}>
            <SelectTrigger aria-label="Microphone">
              <SelectValue placeholder="Choose a microphone" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={DEFAULT_DEVICE} hint={defaultName}>
                System default
              </SelectItem>
              {devices && devices.length > 0 && <SelectSeparator />}
              {devices?.map((d) => (
                <SelectItem key={d.id} value={d.id}>
                  {d.name}
                </SelectItem>
              ))}
              {missing && (
                <SelectItem value={settings.input_device!} disabled>
                  Disconnected microphone
                </SelectItem>
              )}
            </SelectContent>
          </Select>
          {missing && (
            <div className="mt-2">
              <Hint tone="warning">The selected microphone is not connected. The system default is used until it returns.</Hint>
            </div>
          )}
        </Row>
      </Group>
      <GroupLabel>Processing</GroupLabel>
      <Group>
        <Row
          title="Echo cancellation"
          description="Removes sound from your speakers that the microphone picks up. Uses your default output device as the reference."
          control={<Switch aria-label="Echo cancellation" checked={settings.echo_cancellation} onCheckedChange={(v) => update({ echo_cancellation: v })} />}
        />
        <Row
          title="Noise suppression"
          description="Reduces steady background noise, like fans or hum, before audio reaches the speech provider."
          control={<Switch aria-label="Noise suppression" checked={settings.noise_suppression} onCheckedChange={(v) => update({ noise_suppression: v })} />}
        />
      </Group>
      <div className="mt-3">
        <Hint>Processing runs inside Dictation HUD. Some microphones also apply their own processing, which these switches do not control.</Hint>
      </div>
      <GroupLabel>While dictating</GroupLabel>
      <Group>
        <Row
          title="Mute all audio while dictating"
          description="Silences music and videos until you finish. Calls and meetings (Discord, Zoom, Teams, WhatsApp, Meet, and any app using a microphone) keep their sound."
          control={<Switch aria-label="Mute all audio while dictating" checked={settings.mute_audio} onCheckedChange={(v) => update({ mute_audio: v })} />}
        />
        <Row
          title="Dictation sounds"
          description="A short sound when the Flow Bar opens and when it closes."
          control={<Switch aria-label="Dictation sounds" checked={settings.sound_effects} onCheckedChange={(v) => update({ sound_effects: v })} />}
        />
      </Group>
    </>
  );
}

export function SpeechSection() {
  const { settings, update } = useSettings();
  const { overview, reload, fetching } = useProviders(settings?.stt_provider);
  const local = useLocalStt();
  if (!settings || !overview) return <Spinner />;

  const provider = overview.stt.find((p) => p.id === settings.stt_provider) ?? overview.stt[0];
  const remoteCatalog = !!provider.remote_model_setting;
  const modelKey = provider.remote_model_setting ?? (provider.id === 'elevenlabs' ? 'elevenlabs_model' : provider.id === 'local' ? 'local_stt_model' : 'deepgram_model');
  const modelId = provider.id === 'custom' ? settings.custom_speech.model : settings[modelKey];
  const model = provider.models.find((m) => m.id === modelId) ?? (remoteCatalog ? undefined : provider.models.find((m) => m.id === provider.default_model));
  const languages = sortLanguages(model?.languages ?? []);
  const baseLanguage = settings.language.split('-')[0];
  const selectedLanguage = languages.includes(settings.language) ? settings.language : languages.find((code) => code === baseLanguage) ?? '';
  const otherModelWithLang = provider.models.find((m) => m.id !== model?.id && m.languages.includes(settings.language));

  return (
    <>
      <SectionTitle>Speech to text</SectionTitle>
      <Group>
        <Row title="Provider" description="Where your audio is transcribed." control={
          <Select value={provider.id} onValueChange={(v) => update({ stt_provider: v })}>
            <SelectTrigger className="w-[200px]" aria-label="Speech provider">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {overview.stt.map((p) => (
                <SelectItem key={p.id} value={p.id} hint={p.configured || p.key_source === 'pending' ? undefined : p.id === 'custom' ? 'Set up' : p.id === 'local' ? 'No model' : 'No key'}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        } />
        {provider.id === 'custom' ? <CustomConnectionFields operation="speech" saved={settings.custom_speech} keySource={provider.key_source} onChanged={reload} /> :
        <Row title="Model" description={remoteCatalog ? `${provider.name} transcribes the recording when you finish.` : undefined} control={provider.id === 'local' && local.models ? (
          <LocalModelSelect models={local.models} value={model?.id ?? ''} onChange={(v) => update({ local_stt_model: v })} />
        ) : (
          <Select disabled={provider.models.length === 0} value={model?.id ?? ''} onValueChange={(v) => update({ [modelKey]: v })}>
            <SelectTrigger className={remoteCatalog ? "h-auto min-h-9 w-[280px] max-w-full py-2 [&>span]:whitespace-normal [&>span]:break-words" : "w-[200px] max-w-full"} aria-label="Speech model" title={model?.name}>
              <SelectValue placeholder="Choose a model" />
            </SelectTrigger>
            <SelectContent>
              {provider.models.map((m) => (
                <SelectItem key={m.id} value={m.id}>
                  {m.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}>
          {remoteCatalog && <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" variant="secondary" disabled={fetching} onClick={() => void reload(true)}>{fetching ? 'Loading models…' : 'Refresh models'}</Button>
            {overview.speech_catalog_error ? <p role="alert" className="text-sm text-danger">{overview.speech_catalog_error}</p> :
              !fetching && provider.models.length === 0 && <Hint>No transcription models are available.</Hint>}
          </div>}
        </Row>}
        {model && <Row title="Language" description={remoteCatalog || provider.id === 'custom' ? 'Choose a language your model supports, or let it detect the language.' : `${model.languages.length - (model.languages.includes('multi') ? 1 : 0)} languages on ${model.name}.`} control={
          <Select value={selectedLanguage} onValueChange={(v) => update({ language: v })}>
            <SelectTrigger className="h-auto min-h-9 w-[240px] max-w-full py-2 [&>span]:whitespace-normal [&>span]:break-words" aria-label="Dictation language">
              <SelectValue placeholder="Not supported by this model" />
            </SelectTrigger>
            <SelectContent>
              {languages.map((code) => (
                <SelectItem key={code} value={code}>
                  {languageLabel(code)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }>
          {!selectedLanguage && (
            <div className="flex items-center gap-3">
              <Hint tone="warning">{languageLabel(settings.language)} is not available on {model.name}.</Hint>
              {otherModelWithLang && (
                <Button size="sm" variant="secondary" onClick={() => update({ [modelKey]: otherModelWithLang.id })}>
                  Switch to {otherModelWithLang.name}
                </Button>
              )}
            </div>
          )}
        </Row>}
        {provider.id === 'local' && <ModelsFolderRow onChanged={local.reload} />}
      </Group>

      {provider.id === 'custom' ? null : provider.id === 'local' ? (
        local.models ? <LocalModelsGroup models={local.models} reload={local.reload} /> : <Spinner />
      ) : (
        <>
          <GroupLabel>{provider.name} API key</GroupLabel>
          <Group>
            {provider.id === 'elevenlabs' ? (
              <Row title={<span className="flex items-center gap-2">ElevenLabs <KeySourceBadge source={provider.key_source} /></span>}>
                <ElevenLabsPool />
              </Row>
            ) : (
              <Row title={<span className="flex items-center gap-2">{provider.name} <KeySourceBadge source={provider.key_source} /></span>} description={remoteCatalog ? `Speech and AI refinement share this key in ${credentialStore}.` : `Stored in ${credentialStore}. It never leaves the backend.`}>
                <SecretField provider={provider.id} name={provider.name} source={provider.key_source} onChanged={reload} />
              </Row>
            )}
          </Group>
        </>
      )}
    </>
  );
}

function ModelPicker({ provider, value, onChange }: { provider: string; value: string; onChange: (v: string) => void }) {
  const [open, setOpen] = useState(false);
  const [models, setModels] = useState<string[] | null>(null);
  const [query, setQuery] = useState('');
  useEffect(() => {
    if (!open || models) return;
    api.listRefineModels(provider).then(setModels).catch(() => setModels([]));
  }, [open, models, provider]);
  useEffect(() => setModels(null), [provider]);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={`AI model, ${value}`}
          className="flex h-9 w-[300px] max-w-full items-center justify-between gap-2 rounded-lg border border-border bg-card px-3 text-left text-[14px] hover:border-border-strong"
        >
          <span className="truncate">{value}</span>
          <ChevronsUpDown className="size-4 shrink-0 text-ink-muted" strokeWidth={1.75} />
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[360px] max-w-[calc(100vw-24px)] p-0">
        <Command>
          <CommandInput placeholder="Search or type a model id" value={query} onValueChange={setQuery} />
          <CommandList>
            {models === null ? (
              <div className="flex justify-center py-6">
                <Spinner />
              </div>
            ) : (
              <>
                <CommandEmpty>No matching model.</CommandEmpty>
                {query.trim() && !models.includes(query.trim()) && (
                  <CommandItem value={`custom:${query}`} onSelect={() => { onChange(query.trim()); setOpen(false); }}>
                    Use “{query.trim()}”
                  </CommandItem>
                )}
                {models.slice(0, 400).map((m) => (
                  <CommandItem key={m} value={m} onSelect={() => { onChange(m); setOpen(false); }}>
                    <span className="truncate">{m}</span>
                    {m === value && <Check className="ml-auto size-4" strokeWidth={2} />}
                  </CommandItem>
                ))}
              </>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

export function RefinementSection() {
  const { settings, update } = useSettings();
  const { overview, reload } = useProviders();
  if (!settings || !overview) return <Spinner />;
  const provider = overview.refine.find((p) => p.id === settings.ai_provider) ?? overview.refine[0];
  const modelKey = provider.id === 'ollama' ? 'ollama_model' : provider.id === 'lmstudio' ? 'lmstudio_model' : 'openrouter_model';
  const model = settings[modelKey];
  return (
    <>
      <SectionTitle>AI refinement</SectionTitle>
      <Group>
        <Row
          title="AI refinement"
          description="Clean up punctuation, grammar, and filler words with an AI model. When off, no transcript is sent to an AI provider; built-in formatting still runs."
          control={<Switch aria-label="AI refinement" checked={settings.ai_refine} onCheckedChange={(v) => update({ ai_refine: v })} />}
        />
      </Group>
      <fieldset disabled={!settings.ai_refine} className={settings.ai_refine ? 'min-w-0' : 'min-w-0 opacity-50'}>
        <GroupLabel>Model</GroupLabel>
        <Group>
          <Row title="Provider" control={
            <Select value={provider.id} onValueChange={(v) => update({ ai_provider: v })}>
              <SelectTrigger className="w-[200px]" aria-label="AI provider">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {overview.refine.map((p) => (
                  <SelectItem key={p.id} value={p.id} disabled={p.local && !p.installed} hint={providerHint(p)}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          } />
          {provider.id === 'custom' ? (
            <CustomConnectionFields operation="refinement" saved={settings.custom_refinement} keySource={provider.key_source} onChanged={reload} />
          ) : provider.local ? (
            <LocalModelPicker provider={provider.id} name={provider.name} value={model} onChange={(v) => update({ [modelKey]: v })} />
          ) : (
            <>
              <Row title="Model" description="If the model fails or times out, the formatted transcript is pasted instead." control={
                <ModelPicker provider={provider.id} value={model} onChange={(v) => update({ [modelKey]: v })} />
              } />
              <Row title={<span className="flex items-center gap-2">{provider.name} API key <KeySourceBadge source={provider.key_source} /></span>}>
                <SecretField provider={provider.id} name={provider.name} source={provider.key_source} onChanged={reload} />
              </Row>
            </>
          )}
        </Group>
      </fieldset>
    </>
  );
}

const RETENTION = [
  { days: 1, label: '1 day' },
  { days: 7, label: '7 days' },
  { days: 14, label: '14 days' },
  { days: 30, label: '30 days' },
  { days: 90, label: '90 days' },
  { days: 365, label: '1 year' },
  { days: 0, label: 'Forever' },
];

export function HistorySection() {
  const { settings, update } = useSettings();
  const [storage, setStorage] = useState<StorageView | null>(null);
  useEffect(() => {
    const load = () => api.history.storage().then(setStorage).catch(() => {});
    load();
    const un = onHistoryChange(load);
    return () => {
      un.then((f) => f());
    };
  }, []);
  if (!settings) return <Spinner />;
  const days = settings.audio_retention_days;
  const options = RETENTION.some((r) => r.days === days) ? RETENTION : [...RETENTION, { days, label: `${days} days` }];
  return (
    <>
      <SectionTitle>History</SectionTitle>
      <Group>
        <Row
          title="Keep recordings"
          description="Recordings let you replay a dictation or retry its transcript. Older recordings are deleted automatically; transcripts are always kept."
          control={
            <Select value={String(days)} onValueChange={(v) => update({ audio_retention_days: Number(v) })}>
              <SelectTrigger className="w-[150px]" aria-label="Keep recordings">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {options.map((r) => (
                  <SelectItem key={r.days} value={String(r.days)}>
                    {r.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        />
      </Group>
      <GroupLabel>Storage</GroupLabel>
      <Group>
        <Row title="Transcripts" control={<span className="text-[14px] tabular-nums text-ink-muted">{storage ? storage.sessions.toLocaleString() : '–'}</span>} />
        <Row
          title="Recordings"
          description="Stored on this computer only, compressed with Opus."
          control={
            <span className="text-[14px] tabular-nums text-ink-muted">
              {storage ? `${storage.audio_files.toLocaleString()} files · ${bytesLabel(storage.audio_bytes)}` : '–'}
            </span>
          }
        />
      </Group>
    </>
  );
}

const CODING_EXAMPLES: [string, string][] = [
  ['camel case get user name', 'getUserName'],
  ['snake case max retries', 'max_retries'],
  ['pascal case http client', 'HttpClient'],
  ['constant case api url', 'API_URL'],
  ['kebab case main nav', 'main-nav'],
  ['console dot log', 'console.log'],
];

export function FlowBarSection() {
  const { settings, update } = useSettings();
  if (!settings) return <Spinner />;
  return (
    <>
      <SectionTitle>Flow Bar</SectionTitle>
      <Group>
        <Row
          title="Flow Bar position"
          description="Where the Flow Bar appears while you dictate, on the screen of the app you are using."
          control={
            <Select value={settings.flowbar_edge} onValueChange={(v) => update({ flowbar_edge: v as typeof settings.flowbar_edge })}>
              <SelectTrigger className="w-[150px]" aria-label="Flow Bar position">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="bottom">Bottom</SelectItem>
                <SelectItem value="top">Top</SelectItem>
                <SelectItem value="left">Left</SelectItem>
                <SelectItem value="right">Right</SelectItem>
              </SelectContent>
            </Select>
          }
        />
      </Group>
      <p className="mt-3 text-[13px] leading-5 text-ink-muted">
        The Flow Bar appears only while you dictate, on the screen of the app you are dictating into. It never takes focus: click ✕ to cancel or ✓ to finish.
      </p>
    </>
  );
}

export function CodingSection() {
  const { settings, update } = useSettings();
  if (!settings) return <Spinner />;
  return (
    <>
      <SectionTitle>Coding</SectionTitle>
      <Group>
        <Row
          title="Coding awareness"
          description="In code editors (VS Code, Cursor, JetBrains IDEs) and terminals, understand casing commands and code symbols. Terminal commands keep a lowercase first word and get no trailing period."
          control={<Switch aria-label="Coding awareness" checked={settings.coding_awareness} onCheckedChange={(v) => update({ coding_awareness: v })} />}
        />
      </Group>
      <GroupLabel>Say this</GroupLabel>
      <Group className={settings.coding_awareness ? '' : 'opacity-50'}>
        {CODING_EXAMPLES.map(([say, get]) => (
          <div key={say} className="flex items-center justify-between py-3 text-[14px]">
            <span className="text-ink-muted">“{say}”</span>
            <code className="rounded-md bg-card px-2 py-0.5 font-mono text-[13px] text-ink">{get}</code>
          </div>
        ))}
      </Group>
      <p className="mt-3 text-[13px] leading-5 text-ink-muted">A casing command takes the words after it until a pause, a punctuation mark, or a word like “to” or “then”.</p>
    </>
  );
}

export function PrivacySection() {
  const { settings, update } = useSettings();
  if (!settings) return <Spinner />;
  return (
    <>
      <SectionTitle>Privacy</SectionTitle>
      <Group>
        <Row
          title="Context awareness"
          description="Give AI refinement the text just before your cursor so names and tone match. Read only while you dictate, never saved, and never from password or PIN fields."
          control={<Switch aria-label="Context awareness" checked={settings.context_awareness} onCheckedChange={(v) => update({ context_awareness: v })} />}
        />
        <Row
          title="Learn from my corrections"
          description="When you fix a misheard word right after dictating, offer it for your dictionary. Password and PIN fields are never read."
          control={
            <Select value={settings.correction_learning} onValueChange={(v) => update({ correction_learning: v as typeof settings.correction_learning })}>
              <SelectTrigger className="w-[170px]" aria-label="Learn from my corrections">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="suggest">Suggest</SelectItem>
                <SelectItem value="auto">Add automatically</SelectItem>
                <SelectItem value="off">Off</SelectItem>
              </SelectContent>
            </Select>
          }
        />
      </Group>
      <p className="mt-4 text-[13px] leading-5 text-ink-muted">
        Transcripts, recordings, and your dictionary stay on this computer. Text is sent only to the speech provider and, when AI refinement is on, to the AI provider you chose.
      </p>
    </>
  );
}

export function AboutSection() {
  const [version, setVersion] = useState('');
  useEffect(() => {
    getVersion().then(setVersion).catch(() => setVersion('dev'));
  }, []);
  return (
    <>
      <SectionTitle>About</SectionTitle>
      <Group>
        <Row title="Dictation HUD" description={`Version ${version}`} />
        <UpdatesRow />
      </Group>
      <p className="mt-3 px-1 text-xs text-ink-muted">
        Local speech runs on sherpa-onnx. Models: NVIDIA Parakeet, Canary, and FastConformer (CC BY 4.0); OpenAI Whisper and Distil-Whisper (MIT); Moonshine (MIT; non-English models under the non-commercial Moonshine Community License); Qwen3-ASR, Cohere Transcribe, FireRed ASR, Dolphin, Omnilingual ASR, and Zipformer (Apache 2.0); GigaAM (MIT).
      </p>
    </>
  );
}

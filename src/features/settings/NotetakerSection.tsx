import { useEffect, useState } from 'react';
import { Switch } from '@/components/ui/switch';
import { Button } from '@/components/ui/button';
import { Select, SelectContent, SelectItem, SelectSeparator, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/misc';
import { api, errorMessage, onMeetingChange, type MeetingAccess, type MeetingPermissions, type Settings } from '@/lib/api';
import { IS_MAC } from '@/lib/platform';
import { toast } from 'sonner';
import { bytesLabel } from '@/features/history/format';
import { languageLabel, sortLanguages } from '@/lib/languages';
import { useSettings } from './settings-context';
import { Group, GroupLabel, Hint, Row, SectionTitle } from './parts';
import { ModelPicker } from './sections';
import { useProviders } from './useProviders';
import { LocalModelPicker } from './LocalModelPicker';
import { LocalModelSelect } from './LocalSpeech';
import { useLocalStt } from './useLocalStt';
import { providerHint } from './local-llm';

const MODEL_HINT = 'Long meetings are summarized in parts, so smaller models work too.';
/** Select value for "follow the dictation setting" (stored as an empty string). */
const SAME = '__same__';
const LENGTHS = [
  { minutes: 30, label: '30 minutes' },
  { minutes: 60, label: '1 hour' },
  { minutes: 120, label: '2 hours' },
  { minutes: 180, label: '3 hours' },
  { minutes: 240, label: '4 hours' },
];

// Mirrors `Settings::speech_model` and `Settings::chat_model` in settings.rs.
function speechModel(s: Settings, provider: string) {
  if (provider === 'elevenlabs') return s.elevenlabs_model;
  if (provider === 'custom') return s.custom_speech.model;
  if (provider === 'openrouter') return s.openrouter_stt_model;
  if (provider === 'local') return s.local_stt_model;
  return s.deepgram_model;
}
function chatModel(s: Settings, provider: string) {
  if (provider === 'ollama') return s.ollama_model;
  if (provider === 'custom') return s.custom_refinement.model;
  if (provider === 'lmstudio') return s.lmstudio_model;
  return s.openrouter_model;
}

const ACCESS_LABEL: Record<MeetingAccess, string> = {
  allowed: 'Allowed',
  denied: 'Not allowed',
  not_asked: 'Not asked yet',
  unknown: 'Asked on first recording',
};

/** macOS asks for the microphone and for System Audio Recording separately. Shows both and a
 * way to fix each. The status is read again whenever the window comes back into focus, as the
 * user changes it in System Settings. */
function MacAccess() {
  const [access, setAccess] = useState<MeetingPermissions | null>(null);
  useEffect(() => {
    const load = () =>
      api.notetaker
        .permissions()
        .then(setAccess)
        .catch(() => {});
    load();
    window.addEventListener('focus', load);
    const timer = window.setInterval(load, 4000);
    return () => {
      window.removeEventListener('focus', load);
      window.clearInterval(timer);
    };
  }, []);
  if (!access) return null;
  const fix = (kind: 'microphone' | 'system_audio') =>
    void api.notetaker.fixPermission(kind).catch((e) => toast.error('Could not open System Settings', { description: errorMessage(e) }));
  const rows: { kind: 'microphone' | 'system_audio'; title: string; status: MeetingAccess; path: string; what: string }[] = [
    { kind: 'microphone', title: 'Microphone', status: access.microphone, path: access.microphone_path, what: 'Records you, the “You” side.' },
    {
      kind: 'system_audio',
      title: 'System audio',
      status: access.system_audio,
      path: access.system_audio_path,
      what: 'Records what the computer plays, the “Them” side. Without it, that side stays silent.',
    },
  ];
  return (
    <>
      <GroupLabel>macOS access</GroupLabel>
      <Group>
        {rows.map((r) => (
          <Row
            key={r.kind}
            title={r.title}
            description={r.status === 'allowed' ? r.what : `${r.what} Change it in ${r.path}.`}
            control={
              <div className="flex items-center gap-2">
                <span className={r.status === 'denied' ? 'text-[14px] font-medium text-danger' : 'text-[14px] text-ink-muted'}>{ACCESS_LABEL[r.status]}</span>
                {r.status !== 'allowed' && (
                  <Button size="sm" variant="secondary" onClick={() => fix(r.kind)}>
                    {r.status === 'not_asked' ? 'Ask now' : 'Open System Settings'}
                  </Button>
                )}
              </div>
            }
          />
        ))}
      </Group>
    </>
  );
}

export function NotetakerSection({ onNavigate }: { onNavigate: (section: 'speech' | 'refinement') => void }) {
  const { settings, update } = useSettings();
  const { overview } = useProviders(settings?.notetaker_stt_provider || settings?.stt_provider);
  const local = useLocalStt();
  const [audioBytes, setAudioBytes] = useState<number | null>(null);
  useEffect(() => {
    const load = () =>
      api.notetaker
        .storage()
        .then((s) => setAudioBytes(s.audio_bytes))
        .catch(() => {});
    load();
    const un = onMeetingChange(load);
    return () => {
      void un.then((f) => f());
    };
  }, []);
  if (!settings || !overview) return <Spinner />;

  // Transcription: the meeting's own choice, or whatever dictation uses.
  const ownStt = settings.notetaker_stt_provider !== '';
  const stt = overview.stt.find((p) => p.id === (ownStt ? settings.notetaker_stt_provider : settings.stt_provider)) ?? overview.stt[0];
  const sttModelId = ownStt && stt.id !== 'custom' && settings.notetaker_stt_model ? settings.notetaker_stt_model : speechModel(settings, stt.id);
  const sttModel = stt.models.find((m) => m.id === sttModelId) ?? (stt.remote_model_setting ? undefined : stt.models.find((m) => m.id === stt.default_model));
  const sttModelName = stt.id === 'custom' ? settings.custom_speech.model || 'no model set' : (sttModel?.name ?? sttModelId ?? 'no model');
  const savedLanguage = stt.id === settings.stt_provider ? settings.language : (settings.other_stt_languages?.[stt.id] ?? 'en');
  const language = ownStt && settings.notetaker_language ? settings.notetaker_language : savedLanguage;
  const languages = sortLanguages(sttModel?.languages ?? []);
  const shownLanguage = languages.includes(language) ? language : (languages.find((code) => code === language.split('-')[0]) ?? '');

  // Chat: titles, summaries and Ask.
  const ownChat = settings.notetaker_chat_provider !== '';
  const chat = overview.refine.find((p) => p.id === (ownChat ? settings.notetaker_chat_provider : settings.ai_provider)) ?? overview.refine[0];
  const chatModelId = ownChat && settings.notetaker_chat_model ? settings.notetaker_chat_model : chatModel(settings, chat.id);
  const chatReady = chat.local ? chat.installed : chat.configured;

  const minutes = settings.notetaker_max_minutes;
  const lengths = LENGTHS.some((l) => l.minutes === minutes) ? LENGTHS : [...LENGTHS, { minutes, label: `${minutes} minutes` }].sort((a, b) => a.minutes - b.minutes);

  return (
    <>
      <SectionTitle>Notetaker</SectionTitle>
      <Group>
        <Row
          title="Transcription"
          description={ownStt ? 'The speech provider used for meetings.' : `Meetings use ${stt.name}, ${sttModelName}, ${languageLabel(language)}.`}
          control={
            <Select value={ownStt ? stt.id : SAME} onValueChange={(v) => update({ notetaker_stt_provider: v === SAME ? '' : v })}>
              <SelectTrigger className="w-[220px]" aria-label="Meeting transcription provider">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={SAME}>Same as dictation</SelectItem>
                <SelectSeparator />
                {overview.stt.map((p) => (
                  <SelectItem key={p.id} value={p.id} hint={p.configured ? undefined : p.id === 'custom' ? 'Set up' : p.id === 'local' ? 'No model' : 'No key'}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        >
          {!stt.configured && (
            <div className="flex flex-wrap items-center gap-3">
              <Hint tone="warning">
                {stt.id === 'local' ? 'No speech model is installed yet.' : stt.id === 'custom' ? 'The custom speech server is not set up yet.' : `${stt.name} has no API key yet.`} Meetings are still recorded and can be
                transcribed later.
              </Hint>
              <Button size="sm" variant="secondary" onClick={() => onNavigate('speech')}>
                Open Speech to text
              </Button>
            </div>
          )}
        </Row>
        {ownStt && (
          <Row
            title="Model"
            description={stt.id === 'custom' ? 'A custom server has one model, set with its address in Speech to text.' : undefined}
            control={
              stt.id === 'custom' ? (
                <span className="max-w-[260px] truncate text-[14px] text-ink-muted">{sttModelName}</span>
              ) : stt.id === 'local' && local.models ? (
                <LocalModelSelect models={local.models} value={sttModel?.id ?? ''} onChange={(v) => update({ notetaker_stt_model: v })} />
              ) : (
                <Select disabled={stt.models.length === 0} value={sttModel?.id ?? ''} onValueChange={(v) => update({ notetaker_stt_model: v })}>
                  <SelectTrigger className="h-auto min-h-9 w-[220px] max-w-full py-2 [&>span]:whitespace-normal [&>span]:break-words" aria-label="Meeting transcription model" title={sttModel?.name}>
                    <SelectValue placeholder="Choose a model" />
                  </SelectTrigger>
                  <SelectContent>
                    {stt.models.map((m) => (
                      <SelectItem key={m.id} value={m.id}>
                        {m.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )
            }
          />
        )}
        {ownStt && sttModel && (
          <Row
            title="Language"
            description="The language spoken in your meetings. Auto-detect handles mixed languages when the model supports it."
            control={
              <Select value={shownLanguage} onValueChange={(v) => update({ notetaker_language: v })}>
                <SelectTrigger className="h-auto min-h-9 w-[220px] max-w-full py-2 [&>span]:whitespace-normal [&>span]:break-words" aria-label="Meeting language">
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
            }
          >
            {!shownLanguage && <Hint tone="warning">{languageLabel(language)} is not available on {sttModel.name}. Pick another language or model.</Hint>}
          </Row>
        )}
      </Group>

      <GroupLabel>Summaries and Ask</GroupLabel>
      <Group>
        <Row
          title="Chat model"
          description={
            ownChat
              ? 'Writes the title and summary, and answers your questions.'
              : `Titles, summaries and answers use ${chat.name}${chatModelId ? `, ${chatModelId}` : ''}. This works even when AI refinement is off.`
          }
          control={
            <Select value={ownChat ? chat.id : SAME} onValueChange={(v) => update({ notetaker_chat_provider: v === SAME ? '' : v })}>
              <SelectTrigger className="w-[220px]" aria-label="Meeting chat provider">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={SAME}>Same as AI refinement</SelectItem>
                <SelectSeparator />
                {overview.refine.map((p) => (
                  <SelectItem key={p.id} value={p.id} disabled={p.local && !p.installed} hint={providerHint(p)}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        >
          {!chatReady && (
            <div className="flex flex-wrap items-center gap-3">
              <Hint tone="warning">
                {chat.local ? `${chat.name} is not installed.` : chat.id === 'custom' ? 'The custom chat server is not set up yet.' : `${chat.name} has no API key yet.`} Meetings are still transcribed; summaries and
                answers need a chat model.
              </Hint>
              <Button size="sm" variant="secondary" onClick={() => onNavigate('refinement')}>
                Open AI refinement
              </Button>
            </div>
          )}
        </Row>
        {ownChat &&
          (chat.id === 'custom' ? (
            <Row
              title="Model"
              description="A custom server has one model, set with its address in AI refinement."
              control={<span className="max-w-[260px] truncate text-[14px] text-ink-muted">{settings.custom_refinement.model || 'no model set'}</span>}
            />
          ) : chat.local ? (
            <LocalModelPicker provider={chat.id} name={chat.name} value={chatModelId} onChange={(v) => update({ notetaker_chat_model: v })} description={MODEL_HINT} />
          ) : (
            <Row title="Model" description={MODEL_HINT} control={<ModelPicker provider={chat.id} value={chatModelId} onChange={(v) => update({ notetaker_chat_model: v })} />} />
          ))}
        <Row
          title="Summarize when a meeting ends"
          description="Writes a title and a summary after you stop. When off, you can still generate them from the note."
          control={<Switch aria-label="Summarize when a meeting ends" checked={settings.notetaker_auto_summary} onCheckedChange={(v) => update({ notetaker_auto_summary: v })} />}
        />
      </Group>

      <GroupLabel>Recording</GroupLabel>
      <Group>
        <Row
          title="Live transcript"
          description="Shows what is said while the meeting runs. When off, the meeting is only recorded and is transcribed after you stop."
          control={<Switch aria-label="Live transcript" checked={settings.notetaker_live_transcript} onCheckedChange={(v) => update({ notetaker_live_transcript: v })} />}
        />
        <Row
          title="Clean transcript after stopping"
          description="Transcribes the whole recording again with full context. This fixes words the live transcript got wrong."
          control={<Switch aria-label="Clean transcript after stopping" checked={settings.notetaker_second_pass} onCheckedChange={(v) => update({ notetaker_second_pass: v })} />}
        />
        <Row
          title="Stop automatically after"
          description="A forgotten recording stops by itself. It also stops after 15 minutes of silence."
          control={
            <Select value={String(minutes)} onValueChange={(v) => update({ notetaker_max_minutes: Number(v) })}>
              <SelectTrigger className="w-[150px]" aria-label="Stop automatically after">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                {lengths.map((l) => (
                  <SelectItem key={l.minutes} value={String(l.minutes)}>
                    {l.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          }
        />
        <Row
          title="Hide the Notepad from screen sharing"
          description="The Notepad and the recording pill stay visible to you, but not in screen shares, recordings or screenshots."
          control={
            <Switch aria-label="Hide the Notepad from screen sharing" checked={settings.notetaker_hide_from_capture} onCheckedChange={(v) => update({ notetaker_hide_from_capture: v })} />
          }
        />
      </Group>

      {IS_MAC && <MacAccess />}

      <GroupLabel>Storage</GroupLabel>
      <Group>
        <Row
          title="Meeting recordings"
          description="Kept on this computer only, compressed with Opus, until you delete them. Each note’s menu can delete its recording and keep the text."
          control={<span className="text-[14px] tabular-nums text-ink-muted">{audioBytes == null ? '–' : bytesLabel(audioBytes)}</span>}
        />
      </Group>
      <div className="mt-3">
        <Hint>
          Your microphone and the computer’s sound are recorded as two separate tracks, which is how “You” and “Them” are told apart. Audio only goes to the transcription provider above, and text only to the chat model above.
          Pick local models for both to keep everything on this PC.
        </Hint>
      </div>
    </>
  );
}

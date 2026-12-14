// Typed wrappers for backend commands and events. The backend never returns secrets.
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type KeySource = 'saved' | 'dev_env' | 'none' | 'pending';
export type CustomOperation = 'speech' | 'refinement';
export type CustomConnection = { base_url: string; model: string };

export type Settings = {
  version: number;
  auto_paste: boolean;
  smart_paste: boolean;
  autostart: boolean;
  stt_provider: string;
  deepgram_model: string;
  openrouter_stt_model: string;
  elevenlabs_model: string;
  custom_speech: CustomConnection;
  custom_refinement: CustomConnection;
  language: string;
  /** Languages remembered for speech providers that are not the active one. */
  other_stt_languages?: Record<string, string>;
  local_stt_model: string;
  local_model_paths: Record<string, string>;
  local_models_dir: string | null;
  input_device: string | null;
  echo_cancellation: boolean;
  mute_audio: boolean;
  sound_effects: boolean;
  theme: Theme;
  noise_suppression: boolean;
  ai_refine: boolean;
  ai_provider: string;
  openrouter_model: string;
  ollama_model: string;
  lmstudio_model: string;
  /** Days to keep recordings; 0 keeps them forever. */
  audio_retention_days: number;
  flowbar_edge: 'bottom' | 'top' | 'left' | 'right';
  smart_formatting: boolean;
  context_awareness: boolean;
  correction_learning: 'off' | 'suggest' | 'auto';
  coding_awareness: boolean;
  /** Empty follows the dictation speech provider. */
  notetaker_stt_provider: string;
  notetaker_stt_model: string;
  notetaker_language: string;
  /** Empty follows the AI refinement provider. */
  notetaker_chat_provider: string;
  notetaker_chat_model: string;
  notetaker_live_transcript: boolean;
  notetaker_second_pass: boolean;
  notetaker_auto_summary: boolean;
  notetaker_hide_from_capture: boolean;
  notetaker_max_minutes: number;
};

export type SettingsPatch = Partial<Omit<Settings, 'version' | 'autostart' | 'input_device' | 'custom_speech' | 'custom_refinement' | 'other_stt_languages'>> & {
  input_device?: string;
};

export type ModelInfo = { id: string; name: string; languages: string[]; keyterms: boolean };

export type SttProvider = {
  remote_model_setting?: 'openrouter_stt_model' | null;
  id: string;
  name: string;
  models: ModelInfo[];
  default_model: string;
  multi_key: boolean;
  configured: boolean;
  key_source: KeySource;
};

export type RefineProvider = {
  id: string;
  name: string;
  configured: boolean;
  key_source: KeySource;
  local: boolean;
  installed: boolean;
};

export type LocalModel = {
  id: string;
  name: string;
  size_bytes: number;
  usable: boolean;
  thinking: boolean;
};
export type LocalPick = { id: string; name: string; size_bytes: number };
export type LocalLlmState =
  | 'running'
  | 'stopped'
  | 'starting'
  | 'failed'
  | 'not_local'
  | 'not_installed';
export type LocalLlmStatus = {
  installed: boolean;
  state: Exclude<LocalLlmState, 'starting'>;
  models: LocalModel[];
  picks: LocalPick[];
};
export type LlmPullEvent = {
  provider: string;
  model: string;
  pct: number;
  state: 'downloading' | 'done' | 'failed';
  error: string | null;
};

export type LocalSttState = 'installed' | 'linked' | 'missing' | 'downloading' | 'not_installed';
/** Where downloaded speech models go. `custom` is false for the app's own folder. */
export type ModelsFolder = { path: string; custom: boolean };
export type LocalSttModel = {
  id: string;
  name: string;
  size_bytes: number;
  languages: string[];
  state: LocalSttState;
  pct: number | null;
  path: string | null;
};
export type SttDownloadEvent = {
  id: string;
  pct: number;
  state: 'downloading' | 'done' | 'failed' | 'cancelled';
  error: string | null;
};

export type ProvidersOverview = { stt: SttProvider[]; refine: RefineProvider[]; speech_catalog_error?: string | null };

export type Theme = 'light' | 'dark' | 'system';

export type KeyStatus =
  | 'unknown'
  | 'usable'
  | 'low_credit'
  | 'invalid'
  | 'cooldown'
  | 'error'
  | 'no_credit_access'
  | 'refused';

export type PoolKey = {
  id: string;
  label: string;
  status: KeyStatus;
  remaining: number | null;
  limit: number | null;
  last_checked_ms: number | null;
  last_error: string | null;
  active: boolean;
};

export type PoolView = {
  multi: boolean;
  keys: PoolKey[];
  total_remaining: number;
  total_limit: number;
  configured: boolean;
  using_dev_key: boolean;
  last_used_id: string | null;
};

export type SessionStatus =
  | 'in_progress'
  | 'completed'
  | 'cancelled'
  | 'failed'
  | 'no_speech'
  | 'interrupted';

export type HistoryItem = {
  id: string;
  created_at: number;
  ended_at: number | null;
  trigger: string;
  status: SessionStatus;
  failure: string | null;
  provider: string;
  model: string;
  language: string;
  raw_text: string | null;
  formatted_text: string | null;
  final_text: string | null;
  refine_status: string | null;
  delivery_status: string | null;
  delivery_reason: string | null;
  target_app: string | null;
  duration_ms: number | null;
  word_count: number | null;
  retry_of: string | null;
  audio_state: 'staging' | 'encoded' | 'failed' | 'deleted' | null;
  audio_ms: number | null;
  audio_bytes: number | null;
  recovered_from: string | null;
  attempts: number;
};

export type HistoryFilter = 'all' | 'needs_attention' | 'with_audio';
export type HistoryQuery = {
  search?: string;
  filter?: HistoryFilter;
  before?: number;
  before_id?: string;
  limit?: number;
};

export type AttemptRow = {
  id: number;
  kind: string;
  provider: string;
  model: string;
  language: string;
  started_at: number;
  ended_at: number | null;
  status: string;
  error: string | null;
  text: string | null;
  parent_id: number | null;
};

export type TranscriptVersion = {
  id: number;
  attempt_id: number | null;
  kind: string;
  created_at: number;
  raw_text: string;
  formatted_text: string;
  final_text: string;
  refine_status: string;
  provider: string | null;
  model: string | null;
};
export type TextVariant = 'final' | 'before_ai' | 'raw';
export type ShortcutAction = 'dictate' | 'paste_last' | 'paste_before_ai';
export type RetryOptions = { provider: string; model: string; language: string };
export type Draft = {
  id: string;
  created_at: number;
  updated_at: number;
  active: boolean;
  revision: number;
  text: string;
  recordings: number;
};
export type PasteResult = { pasted: boolean; message: string };
export type HistoryDetail = HistoryItem & {
  attempts: AttemptRow[];
  versions: TranscriptVersion[];
  selected_version_id: number | null;
};
export type StorageView = {
  sessions: number;
  audio_files: number;
  audio_bytes: number;
  retention_days: number;
};

export type Term = {
  id: number;
  phrase: string;
  heard: string | null;
  source: 'manual' | 'learned' | 'import';
  status: 'active' | 'suggested';
  uses: number;
  created_at: number;
};
export type TermInput = { phrase: string; heard?: string | null };
export type Snippet = {
  id: number;
  trigger: string;
  expansion: string;
  uses: number;
  created_at: number;
};
export type SnippetInput = { trigger: string; expansion: string };
export type ImportResult = { added: number; skipped: number };

export type HomeStats = Pick<Insights, 'total_words' | 'words_per_minute' | 'current_streak'>;

export type Insights = {
  total_words: number;
  sessions: number;
  words_per_minute: number | null;
  words_this_month: number;
  words_last_month: number;
  minutes_saved: number;
  refined_sessions: number;
  dictionary_fixes: number;
  snippets_used: number;
  apps: { app: string; words: number; sessions: number }[];
  current_streak: number;
  longest_streak: number;
  today: number;
  days: [number, number][];
};

export type ImportReport = {
  found: number;
  added: number;
  duplicates: number;
  rejected: number;
  unverified: number;
  failed: number;
  multi: boolean;
};

// Notetaker
export type MeetingItem = {
  id: string;
  created_at: number;
  updated_at: number;
  title: string;
  status: 'recording' | 'processing' | 'complete';
  /** What the background job is doing: `saving`, `transcribing`, `summarizing`. */
  stage: string | null;
  progress: number | null;
  failure: string | null;
  summary_status: 'none' | 'pending' | 'ready' | 'failed' | 'skipped';
  recorded_ms: number;
  folder_id: string | null;
  preview: string | null;
  has_audio: boolean;
  audio_deleted_at: number | null;
  segments: number;
};
export type MeetingTake = {
  idx: number;
  started_at: number;
  offset_ms: number;
  duration_ms: number;
  audio_state: 'staging' | 'encoded' | 'failed' | 'deleted';
  audio_bytes: number;
  refined: boolean;
};
export type MeetingSegment = {
  id: number;
  take: number;
  channel: 'mic' | 'system';
  /** Key into the note's speakers (`me`, `them`, `s1`, ...). */
  speaker: string;
  start_ms: number;
  end_ms: number;
  text: string;
  edited: boolean;
};
export type MeetingDetail = Omit<MeetingItem, 'preview' | 'segments' | 'has_audio'> & {
  title_source: 'none' | 'auto' | 'user';
  notes: string;
  summary: string | null;
  stt_provider: string;
  stt_model: string;
  language: string;
  speakers: Record<string, string>;
  takes: MeetingTake[];
  segments: MeetingSegment[];
  recording: boolean;
  busy: boolean;
  has_audio: boolean;
  audio_bytes: number;
};
export type MeetingQuery = { search?: string; folder_id?: string; before?: number; before_id?: string; limit?: number };
export type MeetingPatch = { title?: string; notes?: string; folder_id?: string | null };
export type MeetingFolder = { id: string; name: string; created_at: number; notes: number };
export type MeetingMessage = {
  id: number;
  meeting_id: string | null;
  role: 'user' | 'assistant';
  content: string;
  status: 'ok' | 'streaming' | 'failed' | 'stopped';
  model: string | null;
  created_at: number;
};
/** `unknown`: macOS does not say (System Audio Recording has no public status call). */
export type MeetingAccess = 'allowed' | 'denied' | 'not_asked' | 'unknown';
export type MeetingPermissions = {
  microphone: MeetingAccess;
  system_audio: MeetingAccess;
  microphone_path: string;
  system_audio_path: string;
};

export type MeetingLive = {
  meeting_id: string;
  take: number;
  offset_ms: number;
  started_at: number;
  live_text: boolean;
  notice: string | null;
};
export type MeetingLevel = {
  meeting_id: string;
  mic_db: number;
  system_db: number;
  mic_speaking: boolean;
  system_speaking: boolean;
  elapsed_ms: number;
  pending: number;
};
/** Words still being worked out for one side of the call. `key` is where that utterance began. */
export type MeetingInterim = { meeting_id: string; take: number; channel: 'mic' | 'system'; key: number; text: string };
export type MeetingChatEvent = { thread: string; id: number; delta?: string; done?: MeetingMessage };
export type MeetingCopyKind = 'markdown' | 'transcript' | 'summary' | 'notes' | 'message';

export type TestResult = { ok: boolean; message: string };
export type AudioDevice = { id: string; name: string; is_default: boolean };

// Lets the UI run in a plain browser with a mocked backend during development.
type InvokeFn = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
let invokeImpl: InvokeFn = tauriInvoke;
export function setInvokeImpl(fn: InvokeFn) {
  invokeImpl = fn;
}
export const invoke = <T>(cmd: string, args?: Record<string, unknown>) => invokeImpl<T>(cmd, args);

export const api = {
  getShortcut: (action: ShortcutAction) => invoke<string>('get_shortcut', { action }),
  setShortcut: (action: ShortcutAction, combo: string) =>
    invoke<void>('set_shortcut', { action, combo }),
  quickPaste: (variant: TextVariant = 'final') => invoke<PasteResult>('quick_paste', { variant }),
  drafts: {
    list: () => invoke<Draft[]>('drafts_list'),
    create: () => invoke<Draft>('draft_create'),
    activate: (id: string, active: boolean) => invoke<Draft>('draft_activate', { id, active }),
    edit: (id: string, revision: number, text: string) =>
      invoke<Draft>('draft_edit', { id, revision, text }),
    remove: (id: string, revision: number) => invoke<void>('draft_delete', { id, revision }),
    paste: (id: string) => invoke<PasteResult>('draft_paste', { id }),
  },
  getSettings: () => invoke<Settings>('get_settings'),
  updateSettings: (patch: SettingsPatch) => invoke<Settings>('update_settings', { patch }),
  providersOverview: (refreshTranscriptionModels?: boolean) => invoke<ProvidersOverview>('providers_overview', { refreshTranscriptionModels }),
  providerCatalog: (refreshTranscriptionModels?: boolean) => invoke<ProvidersOverview>('providers_overview', { refreshTranscriptionModels, catalogOnly: true }),
  saveCustomConnection: (operation: CustomOperation, baseUrl: string, model: string, key: string | null) =>
    invoke<Settings>('save_custom_connection', { operation, baseUrl, model, key }),
  setProviderKey: (provider: string, secret: string) =>
    invoke<void>('set_provider_key', { provider, secret }),
  clearProviderKey: (provider: string) => invoke<void>('clear_provider_key', { provider }),
  testProvider: (provider: string) => invoke<TestResult>('test_provider', { provider }),
  listRefineModels: (provider: string) => invoke<string[]>('list_refine_models', { provider }),
  localLlm: {
    status: (provider: string) => invoke<LocalLlmStatus>('local_llm_status', { provider }),
    start: (provider: string) => invoke<LocalLlmStatus>('local_llm_start', { provider }),
    pull: (provider: string, model: string) => invoke<void>('local_llm_pull', { provider, model }),
    cancelPull: (provider: string) => invoke<void>('local_llm_cancel_pull', { provider }),
  },
  localStt: {
    models: () => invoke<LocalSttModel[]>('local_stt_models'),
    download: (id: string) => invoke<void>('local_stt_download', { id }),
    cancel: (id: string) => invoke<void>('local_stt_cancel', { id }),
    remove: (id: string) => invoke<void>('local_stt_remove', { id }),
    link: () => invoke<{ id: string; name: string } | null>('local_stt_link'),
    folder: () => invoke<ModelsFolder>('local_stt_folder'),
    chooseFolder: () => invoke<ModelsFolder | null>('local_stt_choose_folder'),
    resetFolder: () => invoke<ModelsFolder>('local_stt_reset_folder'),
  },
  pool: {
    view: () => invoke<PoolView>('elevenlabs_pool_view'),
    add: (secret: string) => invoke<PoolView>('elevenlabs_pool_add', { secret }),
    importText: (text: string) =>
      invoke<{ report: ImportReport; view: PoolView }>('elevenlabs_pool_import', { text }),
    remove: (id: string) => invoke<PoolView>('elevenlabs_pool_remove', { id }),
    clear: () => invoke<PoolView>('elevenlabs_pool_clear'),
    setMulti: (multi: boolean) => invoke<PoolView>('elevenlabs_pool_set_multi', { multi }),
    refresh: () => invoke<PoolView>('elevenlabs_pool_refresh'),
    watch: (active: boolean) => invoke<void>('elevenlabs_pool_watch', { active }),
  },
  history: {
    list: (query: HistoryQuery) => invoke<HistoryItem[]>('history_list', { query }),
    detail: (id: string) => invoke<HistoryDetail>('history_detail', { id }),
    audio: async (id: string): Promise<ArrayBuffer> => {
      // WebKit's message fallback transports Tauri binary responses as JSON byte arrays.
      const data = await invoke<ArrayBuffer | number[]>('history_audio', { id });
      return Array.isArray(data) ? Uint8Array.from(data).buffer : data;
    },
    copy: (id: string, variant: TextVariant = 'final') =>
      invoke<void>('history_copy', { id, variant }),
    retry: (id: string, options?: RetryOptions) =>
      invoke<HistoryItem>('history_retry', { id, options }),
    chooseVersion: (id: string, versionId: number) =>
      invoke<void>('history_choose_version', { id, versionId }),
    fix: (id: string, expected: string, heard: string, replacement: string) =>
      invoke<void>('history_fix', { id, expected, heard, replacement }),
    recover: (id: string) => invoke<HistoryItem>('history_recover', { id }),
    retryRefinement: (id: string) => invoke<HistoryItem>('history_retry_refinement', { id }),
    exportWav: (id: string) => invoke<string>('history_export_wav', { id }),
    showExport: (path: string) => invoke<void>('history_show_export', { path }),
    remove: (id: string, audioOnly: boolean) => invoke<void>('history_delete', { id, audioOnly }),
    storage: () => invoke<StorageView>('history_storage'),
  },
  homeStats: (tzOffsetMinutes: number) => invoke<HomeStats>('home_stats', { tzOffsetMinutes }),
  insights: (tzOffsetMinutes: number) => invoke<Insights>('insights', { tzOffsetMinutes }),
  dictionary: {
    list: () => invoke<Term[]>('dictionary_list'),
    add: (input: TermInput) => invoke<Term>('dictionary_add', { input }),
    update: (id: number, input: TermInput) => invoke<Term>('dictionary_update', { id, input }),
    remove: (id: number) => invoke<void>('dictionary_delete', { id }),
    accept: (id: number) => invoke<void>('dictionary_accept', { id }),
    importText: (text: string) => invoke<ImportResult>('dictionary_import', { text }),
  },
  snippets: {
    list: () => invoke<Snippet[]>('snippets_list'),
    add: (input: SnippetInput) => invoke<Snippet>('snippets_add', { input }),
    update: (id: number, input: SnippetInput) => invoke<Snippet>('snippets_update', { id, input }),
    remove: (id: number) => invoke<void>('snippets_delete', { id }),
  },
  notetaker: {
    list: (query: MeetingQuery = {}) => invoke<MeetingItem[]>('meetings_list', { query }),
    get: (id: string) => invoke<MeetingDetail>('meeting_get', { id }),
    live: () => invoke<MeetingLive | null>('meeting_live'),
    /** Microphone and system-audio access. Always allowed outside macOS. */
    permissions: () => invoke<MeetingPermissions>('meeting_permissions'),
    /** Shows the macOS prompt, or opens System Settings when access was refused before. */
    fixPermission: (kind: 'microphone' | 'system_audio') => invoke<void>('meeting_fix_permission', { kind }),
    start: () => invoke<string>('meeting_start'),
    resume: (id: string) => invoke<string>('meeting_resume', { id }),
    stop: () => invoke<string | null>('meeting_stop'),
    update: (id: string, patch: MeetingPatch) => invoke<void>('meeting_update', { id, patch }),
    remove: (id: string, audioOnly = false) => invoke<void>('meeting_delete', { id, audioOnly }),
    renameSpeaker: (id: string, speaker: string, name: string) => invoke<void>('meeting_rename_speaker', { id, speaker, name }),
    addSpeaker: (id: string, name: string) => invoke<string>('meeting_add_speaker', { id, name }),
    removeSpeaker: (id: string, speaker: string) => invoke<void>('meeting_remove_speaker', { id, speaker }),
    editLines: (ids: number[], text: string) => invoke<void>('meeting_segments_edit', { ids, text }),
    setLinesSpeaker: (ids: number[], speaker: string) => invoke<void>('meeting_segments_speaker', { ids, speaker }),
    deleteLines: (ids: number[]) => invoke<void>('meeting_segments_delete', { ids }),
    /** 16 kHz mono 16-bit samples, both sides mixed. */
    audio: (id: string, startMs: number, lenMs: number) => invoke<ArrayBuffer>('meeting_audio', { id, startMs, lenMs }),
    summarize: (id: string) => invoke<void>('meeting_summarize', { id }),
    retranscribe: (id: string) => invoke<void>('meeting_retranscribe', { id }),
    ask: (meetingId: string | null, question: string) => invoke<MeetingMessage[]>('meeting_ask', { meetingId, question }),
    messages: (meetingId: string | null) => invoke<MeetingMessage[]>('meeting_messages', { meetingId }),
    stopChat: (meetingId: string | null) => invoke<boolean>('meeting_chat_stop', { meetingId }),
    clearChat: (meetingId: string | null) => invoke<void>('meeting_chat_clear', { meetingId }),
    copy: (id: string | null, kind: MeetingCopyKind, messageId?: number) => invoke<void>('meeting_copy', { id, kind, messageId }),
    folders: () => invoke<MeetingFolder[]>('meeting_folders'),
    createFolder: (name: string) => invoke<string>('meeting_folder_create', { name }),
    renameFolder: (id: string, name: string) => invoke<void>('meeting_folder_rename', { id, name }),
    deleteFolder: (id: string) => invoke<void>('meeting_folder_delete', { id }),
    storage: () => invoke<{ audio_bytes: number }>('meeting_storage'),
    openNotepad: (id: string | null, redock = false) => invoke<void>('notepad_open', { id, redock }),
    notepadTarget: () => invoke<string | null>('notepad_target'),
    closeNotepad: () => invoke<void>('notepad_close'),
    openMain: (id: string | null, closeNotepad = false) => invoke<void>('notetaker_open_main', { id, closeNotepad }),
    /** Opens Settings on the Notetaker section in the main window. */
    openSettings: () => invoke<void>('notetaker_open_main', { id: null, settings: true }),
  },
  audioDevices: () => invoke<AudioDevice[]>('audio_devices'),
  getHotkey: () => invoke<string>('get_hotkey'),
  setHotkey: (combo: string) => invoke<void>('set_hotkey', { combo }),
  setAutostart: (enabled: boolean) => invoke<void>('set_autostart', { enabled }),
};

export function onPoolChange(cb: (v: PoolView) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) return Promise.resolve(() => {});
  return listen<PoolView>('elevenlabs://pool', (e) => cb(e.payload));
}

export function onDictationShortcut(cb: (combo: string) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    const handler = (e: Event) => cb((e as CustomEvent<string>).detail);
    window.addEventListener('shortcut://dictate', handler);
    return Promise.resolve(() => window.removeEventListener('shortcut://dictate', handler));
  }
  return listen<string>('shortcut://dictate', (e) => cb(e.payload));
}

export function onHistoryChange(cb: () => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    window.addEventListener('history://changed', cb);
    return Promise.resolve(() => window.removeEventListener('history://changed', cb));
  }
  return listen('history://changed', () => cb());
}

export function onDraftChange(cb: () => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    window.addEventListener('draft://changed', cb);
    return Promise.resolve(() => window.removeEventListener('draft://changed', cb));
  }
  return listen('draft://changed', cb);
}

export function onSttDownload(cb: (e: SttDownloadEvent) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) return Promise.resolve(() => {});
  return listen<SttDownloadEvent>('local://download', (e) => cb(e.payload));
}

export function onLlmPull(cb: (e: LlmPullEvent) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) return Promise.resolve(() => {});
  return listen<LlmPullEvent>('local://llm-pull', (e) => cb(e.payload));
}

export function onLexiconChange(cb: () => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    const listener = () => cb();
    window.addEventListener('lexicon:changed', listener);
    return Promise.resolve(() => window.removeEventListener('lexicon:changed', listener));
  }
  return listen('lexicon://changed', () => cb());
}

/** Backend events; in a plain browser the mock backend dispatches them on `window`. */
function on<T>(name: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    const handler = (e: Event) => cb((e as CustomEvent<T>).detail);
    window.addEventListener(name, handler);
    return Promise.resolve(() => window.removeEventListener(name, handler));
  }
  return listen<T>(name, (e) => cb(e.payload));
}

/** A note changed; `id` is null when the list itself changed (a note was added or removed). */
export const onMeetingChange = (cb: (id: string | null) => void) => on<{ id: string | null }>('meeting://changed', (p) => cb(p?.id ?? null));
export const onMeetingSegment = (cb: (e: { meeting_id: string; segment: MeetingSegment }) => void) => on('meeting://segment', cb);
export const onMeetingInterim = (cb: (e: MeetingInterim) => void) => on('meeting://interim', cb);
export const onMeetingLevel = (cb: (e: MeetingLevel) => void) => on('meeting://level', cb);
export const onMeetingChat = (cb: (e: MeetingChatEvent) => void) => on('meeting://chat', cb);
export const onMeetingNotice = (cb: (e: { meeting_id: string; message: string }) => void) => on('meeting://notice', cb);
/** This window was asked to show a note (or the notes list when `id` is null). Events reach
 * every window, so the payload names the one it is for. */
export const onMeetingOpen = (cb: (id: string | null) => void) =>
  on<{ id: string | null; window?: string }>('meeting://open', (p) => {
    if ((p?.window ?? 'main') === (document.body.dataset.window ?? 'main')) cb(p?.id ?? null);
  });

export function errorMessage(e: unknown) {
  return e instanceof Error ? e.message : String(e);
}

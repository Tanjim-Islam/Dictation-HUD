import { DraftEditorProvider } from './DraftEditorProvider';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api, type Draft, type HistoryDetail, type ProvidersOverview } from '@/lib/api';
import { getSnapshot, sendIntent } from '@/lib/session';
import { FixAndRemember } from './FixAndRemember';
import { VersionComparison } from './VersionComparison';
import { DraftCard } from './DraftCard';

vi.mock('@/lib/session', () => ({
  getSnapshot: vi.fn(),
  onSnapshot: vi.fn(async () => () => {}),
  sendIntent: vi.fn(async () => {}),
}));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const version = {
  id: 1,
  attempt_id: 1,
  kind: 'live',
  created_at: 1,
  raw_text: 'raw',
  formatted_text: 'Before AI.',
  final_text: 'Kept words.',
  refine_status: 'ok',
  provider: 'deepgram',
  model: 'nova-3',
};
const detail = {
  id: 'one',
  provider: 'deepgram',
  language: 'bn',
  audio_state: 'encoded',
  final_text: 'Kept words.',
  selected_version_id: 1,
  versions: [version, { ...version, id: 2, kind: 'retry', final_text: 'Other words.' }],
} as HistoryDetail;
const providers: ProvidersOverview = {
  stt: [
    {
      id: 'deepgram',
      name: 'Deepgram',
      models: [{ id: 'nova-3', name: 'Nova-3', languages: ['en', 'bn'], keyterms: true }],
      default_model: 'nova-3',
      configured: true,
      multi_key: false,
      key_source: 'saved',
    },
    {
      id: 'elevenlabs',
      name: 'ElevenLabs',
      models: [{ id: 'scribe', name: 'Scribe', languages: ['en', 'bn'], keyterms: true }],
      default_model: 'scribe',
      configured: true,
      multi_key: true,
      key_source: 'saved',
    },
  ],
  refine: [],
};

beforeEach(() => {
  vi.mocked(getSnapshot).mockResolvedValue({ session_id: null, phase: 'idle', error: null });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('Fix and remember', () => {
  it('saves both changes in one command and keeps the edit baseline on refresh', async () => {
    const fix = vi.spyOn(api.history, 'fix').mockResolvedValue();
    const changed = vi.fn(async () => {});
    const close = vi.fn();
    const view = render(
      <FixAndRemember id="one" text="city bank" disabled={false} onChanged={changed} onClose={close} />
    );
    fireEvent.change(screen.getByLabelText('Word to fix'), { target: { value: 'city bank' } });
    fireEvent.change(screen.getByLabelText('Correct spelling'), { target: { value: 'Citibank' } });
    view.rerender(
      <FixAndRemember id="one" text="newer transcript" disabled={false} onChanged={changed} onClose={close} />
    );
    fireEvent.click(screen.getByRole('button', { name: 'Fix and save to Dictionary' }));
    await waitFor(() => expect(close).toHaveBeenCalledOnce());
    expect(changed).toHaveBeenCalledOnce();
    expect(fix).toHaveBeenCalledWith('one', 'city bank', 'city bank', 'Citibank');
  });
  it('shows validation failures without losing the typed correction', async () => {
    vi.spyOn(api.history, 'fix').mockRejectedValue(new Error('That word was not found.'));
    render(<FixAndRemember id="one" text="text" disabled={false} onChanged={vi.fn()} onClose={vi.fn()} />);
    fireEvent.change(screen.getByLabelText('Word to fix'), { target: { value: 'typo' } });
    fireEvent.change(screen.getByLabelText('Correct spelling'), { target: { value: 'fixed' } });
    fireEvent.click(screen.getByText('Fix and save to Dictionary'));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('not found'));
    expect((screen.getByLabelText('Correct spelling') as HTMLInputElement).value).toBe('fixed');
  });
});

describe('Compare retries', () => {
  beforeEach(() => {
    vi.spyOn(api, 'providersOverview').mockResolvedValue(providers);
    vi.spyOn(api, 'getSettings').mockResolvedValue({ stt_provider: 'deepgram' } as Awaited<
      ReturnType<typeof api.getSettings>
    >);
  });
  it('uses another provider with the original language, without selecting its result automatically', async () => {
    const retry = vi.spyOn(api.history, 'retry').mockResolvedValue(detail);
    const choose = vi.spyOn(api.history, 'chooseVersion').mockResolvedValue();
    const changed = vi.fn(async () => {});
    render(<VersionComparison detail={detail} disabled={false} onChanged={changed} />);
    await waitFor(() =>
      expect(
        (screen.getByRole('button', { name: 'Try recording' }) as HTMLButtonElement).disabled
      ).toBe(false)
    );
    fireEvent.click(screen.getByRole('button', { name: 'Try recording' }));
    await waitFor(() => expect(changed).toHaveBeenCalledOnce());
    expect(retry).toHaveBeenCalledWith('one', {
      provider: 'elevenlabs',
      model: 'scribe',
      language: 'bn',
    });
    expect(choose).not.toHaveBeenCalled();
  });
  it('keeps the chosen stored version, including when the recording has expired', async () => {
    const choose = vi.spyOn(api.history, 'chooseVersion').mockResolvedValue();
    const changed = vi.fn(async () => {});
    render(
      <VersionComparison
        detail={{ ...detail, audio_state: 'deleted' }}
        disabled={false}
        onChanged={changed}
      />
    );
    expect(screen.queryByText('Try recording')).toBeNull();
    fireEvent.click(screen.getByText('Keep this version'));
    await waitFor(() => expect(choose).toHaveBeenCalledWith('one', 2));
  });
});

describe('Draft controls', () => {
  let draft: Draft;
  beforeEach(() => {
    draft = {
      id: 'draft',
      created_at: 1,
      updated_at: 1,
      revision: 3,
      active: true,
      text: 'First part.',
      recordings: 1,
    };
    vi.spyOn(api.drafts, 'list').mockImplementation(async () => [{ ...draft }]);
  });
  it('pauses through the session actor without pasting', async () => {
    vi.mocked(getSnapshot).mockResolvedValue({
      session_id: 'session',
      phase: 'listening',
      error: null,
      is_draft: true,
    });
    const paste = vi.spyOn(api.drafts, 'paste');
    render(<DraftEditorProvider><DraftCard /></DraftEditorProvider>);
    fireEvent.click(await screen.findByText('Pause recording'));
    await waitFor(() => expect(sendIntent).toHaveBeenCalledWith('finish'));
    expect(paste).not.toHaveBeenCalled();
  });
  it('saves edits using the displayed revision and blocks pasting unsaved text', async () => {
    const edit = vi.spyOn(api.drafts, 'edit').mockImplementation(async (_id, _revision, text) => {
      draft = { ...draft, text, revision: 4 };
      return draft;
    });
    render(<DraftEditorProvider><DraftCard /></DraftEditorProvider>);
    const field = await screen.findByRole('textbox', { name: 'Draft text' });
    await waitFor(() => expect((field as HTMLTextAreaElement).value).toBe('First part.'));
    fireEvent.change(field, { target: { value: 'Edited draft.' } });
    expect(screen.queryByText('Paste draft')).toBeNull();
    fireEvent.click(screen.getByText('Save edits'));
    await waitFor(() => expect(edit).toHaveBeenCalledWith('draft', 3, 'Edited draft.'));
    await screen.findByText('Paste draft');
  });
  it('restores the unsaved text and its revision after leaving History', async () => {
    const save = vi.spyOn(api.drafts, 'edit').mockResolvedValue(draft);
    const page = render(<DraftEditorProvider><DraftCard /></DraftEditorProvider>);
    const field = await screen.findByRole('textbox', { name: 'Draft text' });
    fireEvent.change(field, { target: { value: 'Unsaved across navigation' } });
    page.rerender(<DraftEditorProvider><div>Insights</div></DraftEditorProvider>);
    page.rerender(<DraftEditorProvider><DraftCard /></DraftEditorProvider>);
    const restored = await screen.findByRole('textbox', { name: 'Draft text' });
    expect((restored as HTMLTextAreaElement).value).toBe('Unsaved across navigation');
    fireEvent.click(screen.getByText('Save edits'));
    await waitFor(() => expect(save).toHaveBeenCalledWith('draft', 3, 'Unsaved across navigation'));
  });
  it('preserves the edit when another recording changed the draft', async () => {
    vi.spyOn(api.drafts, 'edit').mockRejectedValue(
      new Error('The draft changed. Reload it before saving your edit.')
    );
    render(<DraftEditorProvider><DraftCard /></DraftEditorProvider>);
    const field = await screen.findByRole('textbox', { name: 'Draft text' });
    fireEvent.change(field, { target: { value: 'My unsaved work' } });
    fireEvent.click(screen.getByText('Save edits'));
    await screen.findByRole('alert');
    expect((field as HTMLTextAreaElement).value).toBe('My unsaved work');
  });
});

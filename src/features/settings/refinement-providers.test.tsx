import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { afterEach, expect, it, vi } from 'vitest';
import { TooltipProvider } from '@/components/ui/tooltip';
import { installMockBackend } from '@/dev/mockBackend';
import { api, setInvokeImpl, type CustomOperation } from '@/lib/api';
import * as platform from '@/lib/platform';
import { SettingsProvider } from './SettingsContext';
import { RefinementSection, SpeechSection } from './sections';

afterEach(() => {
  cleanup();
  setInvokeImpl(tauriInvoke);
  vi.restoreAllMocks();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

it('keeps Mac speech settings usable while Keychain authorization is pending', async () => {
  installMockBackend();
  vi.spyOn(platform, 'IS_MAC', 'get').mockReturnValue(true);
  const catalog = await api.providerCatalog();
  const pending = { ...catalog, stt: catalog.stt.map(p => ({ ...p, key_source: 'pending' as const })) };
  vi.spyOn(api, 'providerCatalog').mockResolvedValue(pending);
  let unlock!: (value: typeof catalog) => void;
  vi.spyOn(api, 'providersOverview').mockReturnValue(new Promise(resolve => { unlock = resolve; }));
  render(<SettingsProvider><SpeechSection /></SettingsProvider>, { wrapper: TooltipProvider });
  await screen.findByRole('combobox', { name: 'Speech provider' });
  await screen.findByText('Checking Keychain…');
  expect(screen.getByRole('combobox', { name: 'Dictation language' })).toBeTruthy();
  unlock(catalog);
  await waitFor(() => expect(screen.queryByText('Checking Keychain…')).toBeNull());
});

it.each(['speech', 'refinement'] as const)('saves a %s endpoint and permits a keyless test', async (operation: CustomOperation) => {
  installMockBackend();
  HTMLElement.prototype.scrollIntoView = vi.fn();
  const speech = operation === 'speech';
  const save = vi.spyOn(api, 'saveCustomConnection');
  const test = vi.spyOn(api, 'testProvider');
  render(
    <SettingsProvider>{speech ? <SpeechSection /> : <RefinementSection />}</SettingsProvider>,
    { wrapper: TooltipProvider },
  );
  const trigger = await screen.findByRole('combobox', { name: speech ? 'Speech provider' : 'AI provider' });
  fireEvent.keyDown(trigger, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: /^Custom/ }), { key: 'Enter' });
  const url = await screen.findByLabelText('API URL');
  const model = screen.getByLabelText('Model ID');
  fireEvent.change(url, { target: { value: `http://localhost:5051/${operation}/v1` } });
  fireEvent.change(model, { target: { value: 'my/model' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save connection' }));
  await screen.findByText('Connection saved.');
  expect(save).toHaveBeenCalledWith(operation, `http://localhost:5051/${operation}/v1`, 'my/model', null);
  fireEvent.click(screen.getByRole('button', { name: 'Test connection' }));
  await screen.findByText('Simulated connection works in browser preview.');
  expect(test).toHaveBeenCalledWith(`custom_${operation}`);
  expect((await api.getSettings())[`custom_${operation}`].model).toBe('my/model');
});

it('offers the supported services and saves the selected provider', async () => {
  installMockBackend();
  HTMLElement.prototype.scrollIntoView = vi.fn();
  render(<SettingsProvider><RefinementSection /></SettingsProvider>, { wrapper: TooltipProvider });
  const trigger = await screen.findByRole('combobox', { name: 'AI provider' });
  fireEvent.keyDown(trigger, { key: 'ArrowDown' });
  const options = await screen.findAllByRole('option');
  expect(options).toEqual(['OpenRouter', 'Ollama', 'LM Studio', 'Custom'].map((name) =>
    screen.getByRole('option', { name: new RegExp('^' + name) })
  ));
  fireEvent.keyDown(screen.getByRole('option', { name: 'Ollama' }), { key: 'Enter' });
  await waitFor(() => expect(trigger.textContent).toBe('Ollama'));
  expect((await api.getSettings()).ai_provider).toBe('ollama');
  expect(screen.queryByRole('listbox')).toBeNull();
});

it('fetches transcription models for speech and saves the speech choice independently', async () => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
  installMockBackend();
  await api.updateSettings({ stt_provider: 'deepgram', language: 'bn' });
  const aiModel = (await api.getSettings()).openrouter_model;
  const overview = vi.spyOn(api, 'providersOverview');
  render(<TooltipProvider><SettingsProvider><SpeechSection /></SettingsProvider></TooltipProvider>);
  const provider = await screen.findByRole('combobox', { name: 'Speech provider' });
  fireEvent.keyDown(provider, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'OpenRouter' }), { key: 'Enter' });
  const refresh = await screen.findByRole('button', { name: 'Refresh models' });
  await waitFor(() => expect(overview).toHaveBeenCalledWith(false));
  await waitFor(() => expect(refresh.hasAttribute('disabled')).toBe(false));
  fireEvent.click(refresh);
  await waitFor(() => expect(overview).toHaveBeenCalledWith(true));
  const model = screen.getByRole('combobox', { name: 'Speech model' });
  const language = screen.getByRole('combobox', { name: 'Dictation language' });
  expect(model.textContent).toBe('ElevenLabs: Scribe v2');
  expect(language.textContent).toBe('English');
  fireEvent.keyDown(model, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'openai/whisper-1' }), { key: 'Enter' });
  await waitFor(async () => expect((await api.getSettings()).openrouter_stt_model).toBe('openai/whisper-1'));
  expect((await api.getSettings()).openrouter_model).toBe(aiModel);
  await expect(api.updateSettings({openrouter_stt_model: 'chat/example'})).rejects.toThrow('transcription catalog');
  expect((await api.getSettings()).openrouter_stt_model).toBe('openai/whisper-1');
  fireEvent.keyDown(language, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'Auto-detect (multilingual)' }), { key: 'Enter' });
  await waitFor(() => expect(language.textContent).toBe('Auto-detect (multilingual)'));
  fireEvent.keyDown(provider, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'Deepgram' }), { key: 'Enter' });
  await waitFor(() => expect(language.textContent).toMatch(/Bengali|Bangla/));
  fireEvent.keyDown(provider, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'OpenRouter' }), { key: 'Enter' });
  await waitFor(() => expect(language.textContent).toBe('Auto-detect (multilingual)'));
  expect(model.textContent).toBe('openai/whisper-1');
});

it('shows the supported language for a saved region and keeps a language when a model cannot use it', async () => {
  installMockBackend();
  HTMLElement.prototype.scrollIntoView = vi.fn();
  await api.updateSettings({ stt_provider: 'elevenlabs', language: 'en-US', deepgram_model: 'nova-3' });
  render(<TooltipProvider><SettingsProvider><SpeechSection /></SettingsProvider></TooltipProvider>);
  const language = await screen.findByRole('combobox', { name: 'Dictation language' });
  expect(language.textContent).toBe('English');
  expect((await api.getSettings()).language).toBe('en-US');
  const provider = screen.getByRole('combobox', { name: 'Speech provider' });
  fireEvent.keyDown(provider, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'Deepgram' }), { key: 'Enter' });
  await waitFor(() => expect(provider.textContent).toBe('Deepgram'));
  fireEvent.keyDown(language, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: /^Bengali/ }), { key: 'Enter' });
  const model = screen.getByRole('combobox', { name: 'Speech model' });
  fireEvent.keyDown(model, { key: 'ArrowDown' });
  fireEvent.keyDown(await screen.findByRole('option', { name: 'Nova-2' }), { key: 'Enter' });
  await waitFor(() => expect(language.textContent).toBe('Not supported by this model'));
  expect((await api.getSettings()).language).toBe('bn');
  fireEvent.click(screen.getByRole('button', { name: 'Switch to Nova-3' }));
  await waitFor(() => expect(language.textContent).toMatch(/^Bengali/));
});

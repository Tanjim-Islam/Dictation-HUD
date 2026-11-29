import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { afterEach, expect, it, vi } from 'vitest';
import { TooltipProvider } from '@/components/ui/tooltip';
import { installMockBackend } from '@/dev/mockBackend';
import { api, setInvokeImpl, type CustomOperation } from '@/lib/api';
import { SettingsProvider } from './SettingsContext';
import { RefinementSection, SpeechSection } from './sections';

afterEach(() => {
  cleanup();
  setInvokeImpl(tauriInvoke);
  vi.restoreAllMocks();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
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

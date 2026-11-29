import { useEffect, useId, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { api, errorMessage, type CustomConnection, type CustomOperation, type KeySource } from '@/lib/api';
import { Row } from './parts';
import { useSettings } from './settings-context';

export function CustomConnectionFields({ operation, saved, keySource, onChanged }: {
  operation: CustomOperation;
  saved: CustomConnection;
  keySource: KeySource;
  onChanged: () => Promise<void>;
}) {
  const { reload } = useSettings();
  const id = useId();
  const [url, setUrl] = useState(saved.base_url);
  const [model, setModel] = useState(saved.model);
  const [key, setKey] = useState('');
  const [removeKey, setRemoveKey] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');
  const [failed, setFailed] = useState(false);
  const hasKey = keySource === 'saved' && url.trim() === saved.base_url;
  const dirty = url.trim() !== saved.base_url || model.trim() !== saved.model || !!key.trim() || removeKey;
  const ready = !!url.trim() && !!model.trim();
  useEffect(() => {
    setUrl(saved.base_url);
    setModel(saved.model);
  }, [saved.base_url, saved.model]);

  async function run(test: boolean) {
    if (busy) return;
    setBusy(true);
    setFailed(false);
    setMessage('');
    try {
      if (test) {
        const result = await api.testProvider(`custom_${operation}`);
        setFailed(!result.ok);
        setMessage(result.message);
      } else {
        await api.saveCustomConnection(operation, url.trim(), model.trim(), key.trim() || (removeKey ? '' : null));
        setKey('');
        setRemoveKey(false);
        await Promise.all([reload(), onChanged()]);
        setMessage('Connection saved.');
      }
    } catch (error) {
      setFailed(true);
      setMessage(errorMessage(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={(event) => { event.preventDefault(); if (ready && dirty) void run(false); }} onChange={() => setMessage('')}>
      <fieldset disabled={busy} className="min-w-0 divide-y divide-border">
        <Row title="API URL" htmlFor={`${id}-url`} description={operation === 'speech'
          ? 'Enter an OpenAI-compatible base URL or the full /audio/transcriptions URL. Audio is sent when you finish recording.'
          : 'Enter an OpenAI-compatible base URL or the full /chat/completions URL.'}>
          <Input id={`${id}-url`} type="url" spellCheck={false} autoComplete="off" placeholder="https://your-server.com/v1"
            value={url} onChange={(e) => { setUrl(e.target.value); setRemoveKey(false); }} required />
        </Row>
        <Row title="Model ID" htmlFor={`${id}-model`}>
          <Input id={`${id}-model`} spellCheck={false} autoComplete="off" placeholder={operation === 'speech' ? 'whisper-1' : 'Enter the model ID from your server'}
            value={model} onChange={(e) => setModel(e.target.value)} required />
        </Row>
        <Row title="API key (optional)" htmlFor={`${id}-key`} description="Leave blank for servers that allow access without a key.">
          <div className="flex flex-wrap items-center gap-2">
            <Input id={`${id}-key`} type="password" autoComplete="new-password" spellCheck={false} className="min-w-32 flex-1"
              placeholder={hasKey && !removeKey ? 'Saved key' : 'Enter an API key'} value={key}
              onChange={(e) => { setKey(e.target.value); setRemoveKey(false); }} />
            {hasKey && !key && <Button type="button" variant="ghost" size="sm" onClick={() => { setRemoveKey(!removeKey); setMessage(''); }}>
              {removeKey ? 'Undo removal' : 'Remove key'}
            </Button>}
          </div>
        </Row>
        <div className="flex flex-wrap items-center gap-2 py-4">
          <Button type="submit" variant="primary" disabled={!dirty || !ready}>Save connection</Button>
          <Button type="button" variant="secondary" disabled={dirty || !ready} onClick={() => void run(true)}
            title={operation === 'speech' ? 'Send one second of generated silence' : 'Send a short sample sentence'}>Test connection</Button>
          <span role="status" className={failed ? 'text-xs text-danger' : 'text-xs text-ink-muted'}>{busy ? 'Working…' : message}</span>
        </div>
      </fieldset>
    </form>
  );
}

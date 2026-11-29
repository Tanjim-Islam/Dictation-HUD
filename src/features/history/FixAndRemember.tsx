import { useState } from 'react';
import { toast } from 'sonner';
import { api, errorMessage } from '@/lib/api';
import { Input } from '@/components/ui/input';
import { Button } from '@/components/ui/button';

export function FixAndRemember({
  id,
  text,
  disabled,
  onClose,
  onChanged,
}: {
  id: string;
  text: string;
  disabled: boolean;
  onClose: () => void;
  onChanged: () => Promise<void>;
}) {
  const [heard, setHeard] = useState('');
  const [replacement, setReplacement] = useState('');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [baseline] = useState(text);
  async function save(e: React.FormEvent) {
    e.preventDefault();
    setSaving(true);
    setError('');
    try {
      await api.history.fix(id, baseline, heard, replacement);
      await onChanged();
      onClose();
      toast.success('Fixed in History and saved to Dictionary');
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }
  return (
    <form
      className="mt-3 space-y-3 rounded-xl border border-border p-4"
      onSubmit={save}
      aria-label="Fix and remember"
    >
      <p className="text-xs leading-5 text-ink-muted">
        Replace every matching word or phrase in this transcript and remember the spelling for
        future dictations. The earlier version stays saved.
      </p>
      <div className="grid grid-cols-2 gap-3">
        <label className="space-y-1 text-xs">
          Word to fix
          <Input
            autoFocus
            value={heard}
            maxLength={80}
            onChange={(e) => setHeard(e.target.value)}
          />
        </label>
        <label className="space-y-1 text-xs">
          Correct spelling
          <Input
            value={replacement}
            maxLength={80}
            onChange={(e) => setReplacement(e.target.value)}
          />
        </label>
      </div>
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
      <div className="flex justify-end gap-2">
        <Button variant="ghost" type="button" disabled={saving} onClick={onClose}>
          Cancel
        </Button>
        <Button
          variant="primary"
          type="submit"
          disabled={
            disabled ||
            saving ||
            !heard.trim() ||
            !replacement.trim() ||
            heard.trim() === replacement.trim()
          }
        >
          {saving ? 'Saving…' : 'Fix and save to Dictionary'}
        </Button>
      </div>
    </form>
  );
}

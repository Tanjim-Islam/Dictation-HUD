import { useCallback, useContext, useEffect, useId, useRef, useState } from 'react';
import { ClipboardPaste, Eraser, Mic, Pause, Plus, Trash2, X } from 'lucide-react';
import { toast } from 'sonner';
import { api, errorMessage, onDraftChange, type Draft } from '@/lib/api';
import { getSnapshot, onSnapshot, sendIntent, type SessionSnapshot } from '@/lib/session';
import { Button } from '@/components/ui/button';
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogTitle } from '@/components/ui/alert-dialog';
import { Textarea } from '@/components/ui/input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';

import { DraftEditorContext } from './draft-editor';

export function DraftCard() {
  const state = useContext(DraftEditorContext);
  if (!state) throw new Error('DraftCard needs DraftEditorProvider');
  const [edit, setEdit] = state;
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [selected, setSelected] = useState(edit?.id ?? '');
  const [editorOpen, setEditorOpen] = useState<boolean | null>(edit ? true : null);
  const [confirm, setConfirm] = useState<{ action: 'clear' | 'delete'; draft: Draft } | null>(null);
  const editorId = useId();
  const openButton = useRef<HTMLButtonElement>(null);
  const newButton = useRef<HTMLButtonElement>(null);
  const actionButton = useRef<HTMLButtonElement | null>(null);
  const textField = useRef<HTMLTextAreaElement>(null);
  const nextFocus = useRef<'header' | 'text' | null>(null);
  const pending = useRef(false);
  const [snapshot, setSnapshot] = useState<SessionSnapshot>({
    session_id: null,
    phase: 'idle',
    error: null,
  });
  const [working, setWorking] = useState(false);
  const [error, setError] = useState('');
  const reload = useCallback(async () => {
    setDrafts(await api.drafts.list());
  }, []);
  useEffect(() => {
    void reload().catch((e) => setError(errorMessage(e)));
    const un = onDraftChange(() => void reload().catch((e) => setError(errorMessage(e))));
    void getSnapshot()
      .then(setSnapshot)
      .catch(() => {});
    const unSession = onSnapshot(setSnapshot);
    return () => {
      un.then((f) => f());
      unSession.then((f) => f());
    };
  }, [reload]);
  const draft = drafts.find((d) => d.id === selected) ?? drafts.find((d) => d.active) ?? drafts[0];
  const expanded = !!draft && (editorOpen ?? draft.active);
  const capturing = snapshot.phase === 'listening' || snapshot.phase === 'preparing';
  const running = snapshot.phase !== 'idle' && snapshot.phase !== 'error';
  const busy = working || running;
  useEffect(() => {
    if (busy || !nextFocus.current) return;
    const element = nextFocus.current === 'text' && expanded ? textField.current : openButton.current ?? newButton.current;
    element?.focus();
    nextFocus.current = null;
  }, [busy, expanded]);
  async function job(run: () => Promise<unknown>) {
    if (pending.current) return;
    pending.current = true;
    setWorking(true);
    setError('');
    try {
      await run();
      await reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      pending.current = false;
      setWorking(false);
    }
  }
  function closeEditor() {
    if (!draft) return;
    void job(async () => {
      if (edit) {
        await api.drafts.edit(edit.id, edit.revision, edit.text);
        setEdit(null);
      }
      if (draft.active) await api.drafts.activate(draft.id, false);
      nextFocus.current = 'header';
      setEditorOpen(false);
    });
  }
  function confirmAction() {
    if (!confirm) return;
    const { action, draft: target } = confirm;
    setConfirm(null);
    void job(async () => {
      if (action === 'clear') {
        await api.drafts.edit(target.id, target.revision, '');
        setEdit(null);
        nextFocus.current = 'text';
        toast.success('Draft text cleared');
      } else {
        await api.drafts.remove(target.id, target.revision);
        setEdit(null);
        setSelected('');
        setEditorOpen(null);
        toast.success('Draft deleted');
        nextFocus.current = 'header';
      }
    });
  }
  return (
    <section
      aria-label="Draft and quick paste"
      className="mt-5 rounded-2xl border border-border p-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold">Pause and continue</h2>
          <p className="mt-1 text-xs text-ink-muted">
            Collect several recordings, then paste one draft.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="secondary" disabled={busy}>
                <ClipboardPaste /> Quick paste
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem
                onSelect={() =>
                  job(async () => {
                    const r = await api.quickPaste();
                    toast.success(r.message);
                  })
                }
              >
                Last dictation
              </DropdownMenuItem>
              <DropdownMenuItem
                onSelect={() =>
                  job(async () => {
                    const r = await api.quickPaste('before_ai');
                    toast.success(r.message);
                  })
                }
              >
                Last dictation, before AI
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          {draft && !expanded && (
            <Button ref={openButton} variant="secondary" aria-expanded={false} aria-controls={editorId}
              onClick={() => { nextFocus.current = 'text'; setEditorOpen(true); }}>
              Open saved drafts
            </Button>
          )}
          <Button
            ref={newButton}
            variant="secondary"
            disabled={busy || !!edit}
            onClick={() =>
              job(async () => {
                const d = await api.drafts.create();
                nextFocus.current = 'text';
                setSelected(d.id);
                setEditorOpen(true);
              })
            }
          >
            <Plus /> New draft
          </Button>
        </div>
      </div>
      {draft && expanded && (
        <div id={editorId} className="mt-4 border-t border-border pt-4">
          <div className="mb-3 flex flex-wrap items-center gap-3">
            <Select value={draft.id} disabled={busy || !!edit} onValueChange={(id) => { setSelected(id); setEditorOpen(true); }}>
              <SelectTrigger className="max-w-[280px]" aria-label="Saved draft">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {drafts.map((d, i) => (
                  <SelectItem key={d.id} value={d.id}>
                    Draft {drafts.length - i}
                    {d.active ? ' · collecting' : ' · saved'}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <span className="whitespace-nowrap text-xs text-ink-muted">
              {draft.recordings} {draft.recordings === 1 ? 'recording' : 'recordings'}
            </span>
            <Button variant="ghost" className="ml-auto" disabled={busy} onClick={closeEditor}
              aria-expanded={true} aria-controls={editorId}>
              <X /> {edit ? 'Save and close' : 'Close draft'}
            </Button>
          </div>
          <Textarea
            ref={textField}
            aria-label="Draft text"
            className="min-h-[120px] max-h-[320px] leading-6"
            value={edit?.id === draft.id ? edit.text : draft.text}
            disabled={busy}
            maxLength={200000}
            placeholder="Record the first part, pause, then continue whenever you are ready."
            onChange={(e) =>
              setEdit({
                id: draft.id,
                revision: edit?.revision ?? draft.revision,
                text: e.target.value,
              })
            }
          />
          <p className="mt-2 text-xs leading-5 text-ink-muted">
            {draft.active
              ? 'Draft mode is on. Your dictation shortcut adds to this draft. Press it again to pause. Recordings are saved without pasting.'
              : drafts.some((d) => d.active)
                ? 'This draft is saved. Your dictation shortcut is currently adding to another draft. Continue switches to this one.'
                : 'This draft is saved. Continue adds more recordings; your usual shortcut currently pastes individual dictations.'}
          </p>
          <div className="mt-3 flex flex-wrap items-center gap-2">
            {edit ? (
              <>
                <Button
                  variant="primary"
                  disabled={busy}
                  onClick={() =>
                    job(async () => {
                      await api.drafts.edit(edit.id, edit.revision, edit.text);
                      setEdit(null);
                    })
                  }
                >
                  Save edits
                </Button>
                <Button variant="ghost" disabled={busy} onClick={() => setEdit(null)}>
                  Cancel edits
                </Button>
              </>
            ) : (
              <>
                {capturing && snapshot.is_draft ? (
                  <Button
                    variant="primary"
                    disabled={working}
                    onClick={() => job(() => sendIntent('finish'))}
                  >
                    <Pause /> Pause recording
                  </Button>
                ) : (
                  <Button
                    variant="secondary"
                    disabled={busy}
                    onClick={() =>
                      job(async () => {
                        await api.drafts.activate(draft.id, true);
                        await sendIntent('start');
                      })
                    }
                  >
                    <Mic /> Continue recording
                  </Button>
                )}
                {draft.active && (
                  <Button
                    variant="ghost"
                    disabled={busy}
                    onClick={() => job(() => api.drafts.activate(draft.id, false))}
                  >
                    Stop adding
                  </Button>
                )}
                <Button
                  variant="primary"
                  className="ml-auto"
                  disabled={busy || !draft.text.trim()}
                  onClick={() =>
                    job(async () => {
                      const r = await api.drafts.paste(draft.id);
                      toast.success(r.message);
                    })
                  }
                >
                  <ClipboardPaste /> Paste draft
                </Button>
              </>
            )}
          </div>
          <div className="mt-3 flex flex-wrap gap-1 border-t border-border pt-2">
            <Button variant="ghost" disabled={busy || !(edit?.text || draft.text)}
              onClick={(event) => {
                actionButton.current = event.currentTarget;
                setConfirm({ action: 'clear', draft: { ...draft, revision: edit?.revision ?? draft.revision } });
              }}>
              <Eraser /> Clear text
            </Button>
            <Button variant="danger-ghost" disabled={busy}
              onClick={(event) => {
                actionButton.current = event.currentTarget;
                setConfirm({ action: 'delete', draft: { ...draft, revision: edit?.revision ?? draft.revision } });
              }}>
              <Trash2 /> Delete draft
            </Button>
          </div>
        </div>
      )}
      <AlertDialog open={!!confirm} onOpenChange={(open) => { if (!open) setConfirm(null); }}>
        <AlertDialogContent onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (actionButton.current?.isConnected) actionButton.current.focus();
        }}>
          <AlertDialogTitle>{confirm?.action === 'clear' ? 'Clear draft text?' : 'Delete this draft?'}</AlertDialogTitle>
          <AlertDialogDescription>
            {confirm?.action === 'clear'
              ? 'This empties the draft so you can start writing again.'
              : 'This permanently removes the saved draft.'} Your recordings and transcripts stay in History.
          </AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction destructive disabled={busy} onClick={confirmAction}>
              {confirm?.action === 'clear' ? 'Clear text' : 'Delete draft'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      {error && (
        <p role="alert" className="mt-3 text-sm text-danger">
          {error}
        </p>
      )}
    </section>
  );
}

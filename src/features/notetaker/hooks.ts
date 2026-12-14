// Data hooks for one note and for an Ask thread. Rust is the source of truth; these mirror it.
import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { placeSegment } from './model';
import { api, errorMessage, onMeetingChange, onMeetingChat, onMeetingInterim, onMeetingNotice, onMeetingSegment, type MeetingDetail, type MeetingFolder, type MeetingInterim, type MeetingMessage } from '@/lib/api';

const NO_DRAFTS: MeetingInterim[] = [];

export type NoteState = {
  note: MeetingDetail | null;
  /** Words in progress while recording, at most one entry per side of the call. Never stored. */
  drafts: MeetingInterim[];
  /** The note was deleted (here or in another window). */
  missing: boolean;
  error: string | null;
  reload: () => void;
  /** Applies a change on screen right away; the next reload confirms it. */
  patch: (change: Partial<MeetingDetail>) => void;
};

export function useNote(id: string): NoteState {
  const [note, setNote] = useState<MeetingDetail | null>(null);
  const [drafts, setDrafts] = useState(NO_DRAFTS);
  const [missing, setMissing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const flight = useRef({ running: false, again: false, id });

  const reload = useCallback(() => {
    const f = flight.current;
    if (f.id !== id) flight.current = { running: false, again: false, id };
    const mine = flight.current;
    // One request at a time; changes that arrive meanwhile cause exactly one more.
    if (mine.running) {
      mine.again = true;
      return;
    }
    mine.running = true;
    void (async () => {
      try {
        const next = await api.notetaker.get(id);
        if (flight.current !== mine) return;
        setNote(next);
        setError(null);
        setMissing(false);
      } catch (e) {
        if (flight.current !== mine) return;
        const message = errorMessage(e);
        if (/no longer exists/i.test(message)) setMissing(true);
        else setError(message);
      } finally {
        mine.running = false;
        if (flight.current === mine && mine.again) {
          mine.again = false;
          reload();
        }
      }
    })();
  }, [id]);

  useEffect(() => {
    setNote(null);
    setDrafts(NO_DRAFTS);
    setMissing(false);
    setError(null);
    reload();
    const unChange = onMeetingChange((changed) => {
      if (changed === id || changed === null) reload();
    });
    // Live text is added in place so a long transcript is not fetched again for every line.
    const unSegment = onMeetingSegment((e) => {
      if (e.meeting_id !== id) return;
      setNote((n) => {
        const segments = n ? placeSegment(n.segments, e.segment) : null;
        return n && segments !== n.segments ? { ...n, segments: segments! } : n;
      });
      // These words are final now. A draft that began later belongs to the next utterance and stays.
      setDrafts((list) => {
        const next = list.filter((d) => d.channel !== e.segment.channel || d.key >= e.segment.end_ms);
        return next.length === list.length ? list : next;
      });
    });
    const unInterim = onMeetingInterim((e) => {
      if (e.meeting_id !== id) return;
      setDrafts((list) => {
        if (e.text.trim()) return [...list.filter((d) => d.channel !== e.channel), e];
        // An utterance that is over only takes its own words away.
        const next = list.filter((d) => d.channel !== e.channel || d.key !== e.key);
        return next.length === list.length ? list : next;
      });
    });
    const unNotice = onMeetingNotice((e) => {
      if (e.meeting_id === id) toast.message(e.message, { duration: 8000 });
    });
    return () => {
      void unChange.then((f) => f());
      void unSegment.then((f) => f());
      void unInterim.then((f) => f());
      void unNotice.then((f) => f());
    };
  }, [id, reload]);

  // Words in progress only make sense while recording.
  const recording = note?.recording ?? false;
  useEffect(() => {
    if (!recording) setDrafts(NO_DRAFTS);
  }, [recording]);

  const patch = useCallback((change: Partial<MeetingDetail>) => setNote((n) => (n ? { ...n, ...change } : n)), []);
  return { note, drafts: recording ? drafts : NO_DRAFTS, missing, error, reload, patch };
}

export type Chat = {
  messages: MeetingMessage[];
  loaded: boolean;
  /** An answer is being written. */
  busy: boolean;
  ask: (question: string) => Promise<boolean>;
  stop: () => void;
  clear: () => Promise<void>;
};

/** One Ask thread: a note's, or the one across all notes when `meetingId` is null. */
export function useChat(meetingId: string | null): Chat {
  const [messages, setMessages] = useState<MeetingMessage[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [sending, setSending] = useState(false);
  // Pieces can arrive before `ask` returns the rows they belong to.
  const early = useRef(new Map<number, { text: string; done?: MeetingMessage }>());
  const stopWanted = useRef(false);
  const thread = meetingId ?? 'all';

  useEffect(() => {
    let active = true;
    setMessages([]);
    setLoaded(false);
    early.current.clear();
    api.notetaker
      .messages(meetingId)
      .then((rows) => {
        if (!active) return;
        setMessages(rows);
        setLoaded(true);
      })
      .catch(() => active && setLoaded(true));
    const un = onMeetingChat((e) => {
      if (e.thread !== thread) return;
      setMessages((list) => {
        if (!list.some((m) => m.id === e.id)) {
          const held = early.current.get(e.id) ?? { text: '' };
          early.current.set(e.id, { text: held.text + (e.delta ?? ''), done: e.done ?? held.done });
          return list;
        }
        return list.map((m) => (m.id !== e.id ? m : e.done ? e.done : { ...m, content: m.content + (e.delta ?? '') }));
      });
    });
    return () => {
      active = false;
      void un.then((f) => f());
    };
  }, [meetingId, thread]);

  const ask = useCallback(
    async (question: string) => {
      const text = question.trim();
      if (!text) return false;
      // The question shows at once; the stored rows take its place when the app has them.
      const now = Date.now();
      const pending: MeetingMessage[] = [
        { id: -now, meeting_id: meetingId, role: 'user', content: text, status: 'ok', model: null, created_at: now },
        { id: -now - 1, meeting_id: meetingId, role: 'assistant', content: '', status: 'streaming', model: null, created_at: now },
      ];
      const settled = (list: MeetingMessage[]) => list.filter((m) => !pending.some((p) => p.id === m.id));
      stopWanted.current = false;
      setSending(true);
      setMessages((list) => [...list, ...pending]);
      try {
        const rows = await api.notetaker.ask(meetingId, text);
        if (stopWanted.current) void api.notetaker.stopChat(meetingId).catch(() => {});
        setMessages((list) => [
          ...settled(list),
          ...rows.map((row) => {
            const held = early.current.get(row.id);
            early.current.delete(row.id);
            return held ? (held.done ?? { ...row, content: row.content + held.text }) : row;
          }),
        ]);
        return true;
      } catch (e) {
        setMessages(settled);
        toast.error('Could not ask', { description: errorMessage(e) });
        return false;
      } finally {
        setSending(false);
      }
    },
    [meetingId],
  );

  const stop = useCallback(() => {
    // Pressed before the app has the question: remembered, and applied once it does.
    stopWanted.current = true;
    void api.notetaker.stopChat(meetingId).catch(() => {});
  }, [meetingId]);

  const clear = useCallback(async () => {
    try {
      await api.notetaker.clearChat(meetingId);
      setMessages([]);
    } catch (e) {
      toast.error('Could not clear the chat', { description: errorMessage(e) });
    }
  }, [meetingId]);

  const busy = sending || messages.some((m) => m.status === 'streaming');
  return { messages, loaded, busy, ask, stop, clear };
}

/** Text the user types, saved a moment after they stop. Server changes are taken only while the
 * field is clean, so typing is never overwritten by a reload. */
export function useDraft(saved: string, save: (value: string) => Promise<void>, delay = 700) {
  const [value, setValue] = useState(saved);
  const dirty = useRef(false);
  const timer = useRef(0);
  const latest = useRef({ value, save });
  latest.current = { value, save };

  useEffect(() => {
    if (!dirty.current) setValue(saved);
  }, [saved]);

  const flush = useCallback(() => {
    window.clearTimeout(timer.current);
    if (!dirty.current) return;
    dirty.current = false;
    void latest.current.save(latest.current.value).catch((e) => {
      dirty.current = true;
      toast.error('Not saved', { description: errorMessage(e) });
    });
  }, []);

  const change = useCallback(
    (next: string) => {
      dirty.current = true;
      setValue(next);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(flush, delay);
    },
    [flush, delay],
  );

  // Leaving the view saves what is pending.
  useEffect(() => flush, [flush]);
  return { value, change, flush };
}

/** The folders list, kept current as notes and folders change. */
export function useFolders() {
  const [folders, setFolders] = useState<MeetingFolder[]>([]);
  const reload = useCallback(() => {
    api.notetaker
      .folders()
      .then(setFolders)
      .catch(() => {});
  }, []);
  useEffect(() => {
    reload();
    const un = onMeetingChange(() => reload());
    return () => {
      void un.then((f) => f());
    };
  }, [reload]);
  return { folders, reload };
}

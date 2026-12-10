// What is being recorded right now, shared by every Notetaker view in a window.
// Rust owns the state; this only mirrors `meeting_live` and the level events.
import { useEffect, useSyncExternalStore } from 'react';
import { api, onMeetingChange, onMeetingLevel, type MeetingLevel, type MeetingLive } from '@/lib/api';

type Listener = () => void;

function store<T>(initial: T) {
  let value = initial;
  const listeners = new Set<Listener>();
  return {
    get: () => value,
    set(next: T) {
      if (Object.is(next, value)) return;
      value = next;
      listeners.forEach((l) => l());
    },
    subscribe(l: Listener) {
      listeners.add(l);
      return () => {
        listeners.delete(l);
      };
    },
  };
}

const liveStore = store<MeetingLive | null>(null);
const levelStore = store<MeetingLevel | null>(null);
let users = 0;
let stop: (() => void) | null = null;

function sameLive(a: MeetingLive | null, b: MeetingLive | null) {
  return a?.meeting_id === b?.meeting_id && a?.take === b?.take && a?.live_text === b?.live_text && a?.notice === b?.notice;
}

async function refresh() {
  try {
    const next = await api.notetaker.live();
    if (!sameLive(next, liveStore.get())) liveStore.set(next);
    if (!next) levelStore.set(null);
  } catch {
    // The next change event retries.
  }
}

function start() {
  void refresh();
  const unChange = onMeetingChange(() => void refresh());
  const unLevel = onMeetingLevel((level) => levelStore.set(level));
  stop = () => {
    void unChange.then((f) => f());
    void unLevel.then((f) => f());
  };
}

/** Keeps the live mirror running while any component in the window uses it. */
function useLiveSource() {
  useEffect(() => {
    if (users++ === 0) start();
    return () => {
      if (--users === 0) {
        stop?.();
        stop = null;
      }
    };
  }, []);
}

/** The recording in progress, or null. */
export function useLive(): MeetingLive | null {
  useLiveSource();
  return useSyncExternalStore(liveStore.subscribe, liveStore.get);
}

/** Levels and the running timer, about twelve times a second. Use in small leaf components. */
export function useLevel(): MeetingLevel | null {
  useLiveSource();
  return useSyncExternalStore(levelStore.subscribe, levelStore.get);
}

/** Recorded time of the live note, falling back to the wall clock before the first level event. */
export function liveElapsed(live: MeetingLive, level: MeetingLevel | null, now = Date.now()) {
  if (level && level.meeting_id === live.meeting_id) return level.elapsed_ms;
  return live.offset_ms + Math.max(0, now - live.started_at);
}

/** Lets a view show the new state without waiting for the next event (after Start or Stop). */
export function refreshLive() {
  return refresh();
}

import { invoke } from './api';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type Phase =
  | 'idle'
  | 'preparing'
  | 'listening'
  | 'finalizing'
  | 'processing'
  | 'delivering'
  | 'error';

export type SessionSnapshot = {
  session_id: string | null;
  phase: Phase;
  error: string | null;
  reconnecting?: boolean;
  is_draft?: boolean;
};

export type Intent = 'toggle' | 'start' | 'finish' | 'cancel';

export function sendIntent(intent: Intent, source: 'flow_bar' | 'app' = 'app') {
  return invoke('session_intent', { intent, source });
}

export function getSnapshot() {
  return invoke<SessionSnapshot>('session_snapshot');
}

export function onSnapshot(cb: (s: SessionSnapshot) => void): Promise<UnlistenFn> {
  if (!('__TAURI_INTERNALS__' in window)) {
    const listener = (e: Event) => cb((e as CustomEvent<SessionSnapshot>).detail);
    window.addEventListener('session://snapshot', listener);
    return Promise.resolve(() => window.removeEventListener('session://snapshot', listener));
  }
  return listen<SessionSnapshot>('session://snapshot', (e) => cb(e.payload));
}

export const CAPTURE_PHASES: Phase[] = ['preparing', 'listening', 'finalizing'];

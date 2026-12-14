import React from 'react';
import ReactDOM from 'react-dom/client';
import './styles/globals.css';
import { applyCachedTheme } from './lib/theme';

// Legacy mirror of audio flags; settings are owned by Rust now.
try {
  window.localStorage.removeItem('dictation-audio-flags');
} catch {
  // storage unavailable
}

const hash = window.location.hash;
type WindowKind = 'flowbar' | 'meetingpill' | 'notepad' | 'main';
const kind: WindowKind = hash.includes('flowbar') ? 'flowbar' : hash.includes('meetingpill') ? 'meetingpill' : hash.includes('notepad') ? 'notepad' : 'main';
document.body.setAttribute('data-window', kind);
// The Flow Bar and the meeting pill are always dark; the other windows follow the Theme setting.
if (kind === 'main' || kind === 'notepad') applyCachedTheme();

async function view(): Promise<React.ComponentType> {
  if (kind === 'flowbar') return (await import('./windows/flowbar/FlowBar')).FlowBar;
  if (kind === 'meetingpill') return (await import('./windows/meetingpill/MeetingPill')).MeetingPill;
  if (kind === 'notepad') return (await import('./windows/notepad/Notepad')).Notepad;
  return (await import('./app/App')).App;
}

async function start() {
  // Browser preview (no Tauri): mock the backend so the UI can be inspected in isolation.
  if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
    const { installMockBackend } = await import('./dev/mockBackend');
    installMockBackend();
  }
  const WindowView = await view();
  ReactDOM.createRoot(document.getElementById('root')!).render(<React.StrictMode><WindowView /></React.StrictMode>);
}

start();

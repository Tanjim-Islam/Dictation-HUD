import { useCallback, useEffect, useState } from 'react';
import { MotionConfig } from 'motion/react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { toast } from 'sonner';
import { Minus, X } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/misc';
import { TooltipProvider } from '@/components/ui/tooltip';
import { Toaster } from '@/components/ui/toaster';
import { NoteView } from '@/features/notetaker/NoteView';
import { refreshLive, useLive } from '@/features/notetaker/live';
import { SettingsProvider } from '@/features/settings/SettingsContext';
import { useSettings } from '@/features/settings/settings-context';
import { api, errorMessage, onMeetingOpen } from '@/lib/api';
import { IS_MAC } from '@/lib/platform';
import { useThemeSync } from '@/lib/theme';
import { cn } from '@/lib/utils';

const inTauri = '__TAURI_INTERNALS__' in window;

function ThemeSync() {
  useThemeSync(useSettings().settings?.theme);
  return null;
}

function CaptionButton({ label, onClick, danger, children }: { label: string; onClick: () => void; danger?: boolean; children: React.ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cn('flex h-11 w-[42px] shrink-0 items-center justify-center text-ink/80 transition-colors duration-100 [&_svg]:stroke-[1.5]', danger ? 'hover:bg-[#c42b1c] hover:text-white' : 'hover:bg-surface-strong')}
    >
      {children}
    </button>
  );
}

/** Window buttons. Close only hides the Notepad: a recording keeps running and the pill takes over.
 * macOS draws its own traffic-light buttons in the title bar instead. */
function WindowButtons() {
  if (IS_MAC) return null;
  return (
    <div className="ml-1 flex items-stretch">
      <CaptionButton label="Minimize" onClick={() => inTauri && void getCurrentWindow().minimize()}>
        <Minus className="size-4" />
      </CaptionButton>
      <CaptionButton label="Close" danger onClick={() => void api.notetaker.closeNotepad()}>
        <X className="size-[17px]" />
      </CaptionButton>
    </div>
  );
}

function Empty() {
  const live = useLive();
  const [starting, setStarting] = useState(false);
  const start = async () => {
    setStarting(true);
    try {
      // Rust shows the new note here once the recording has started.
      await api.notetaker.start();
      await refreshLive();
    } catch (e) {
      toast.error('Could not start the Notetaker', { description: errorMessage(e) });
    } finally {
      setStarting(false);
    }
  };
  return (
    <div className="flex h-full flex-col">
      <div className={cn('flex h-11 shrink-0 select-none items-center', IS_MAC && 'pl-[76px]')} data-tauri-drag-region>
        <div className="h-full flex-1" data-tauri-drag-region />
        <WindowButtons />
      </div>
      <div className="flex flex-1 flex-col items-center justify-center gap-2 px-8 pb-16 text-center">
        <h1 className="font-display text-[28px] leading-tight tracking-[-0.01em]">No note is open</h1>
        <p className="max-w-[320px] text-[14px] leading-5 text-ink-muted">Start the Notetaker when a meeting begins, or open a past note from Dictation HUD.</p>
        <div className="mt-4 flex flex-wrap justify-center gap-2">
          <Button variant="primary" className="rounded-full px-5" disabled={starting || !!live} onClick={() => void start()}>
            {starting && <Spinner className="text-panel" />}
            Start Notetaker
          </Button>
          <Button variant="secondary" className="rounded-full px-5" onClick={() => void api.notetaker.openMain(null, true)}>
            All notes
          </Button>
        </div>
      </div>
    </div>
  );
}

/**
 * The Notepad window: one note, docked beside the meeting. Rust decides which note it shows
 * (`notepad_target` on load, `meeting://open` afterwards) and where the window sits.
 */
export function Notepad() {
  // `undefined` until Rust has answered, then a note id or null.
  const [id, setId] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    let active = true;
    const un = onMeetingOpen((next) => active && setId(next));
    api.notetaker
      .notepadTarget()
      .then((target) => active && setId((current) => current ?? target))
      .catch(() => active && setId((current) => current ?? null));
    return () => {
      active = false;
      void un.then((f) => f());
    };
  }, []);

  const toMain = useCallback(() => void api.notetaker.openMain(id ?? null, true), [id]);
  const gone = useCallback(() => {
    setId(null);
    void api.notetaker.closeNotepad();
  }, []);

  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={400}>
        <SettingsProvider>
          <ThemeSync />
          <div className="h-full bg-panel">
            {id === undefined ? (
              <div className="flex h-full items-center justify-center">
                <Spinner />
              </div>
            ) : id ? (
              <NoteView key={id} id={id} variant="notepad" onBack={toMain} onGone={gone} onOpenSettings={() => void api.notetaker.openSettings()} trailing={<WindowButtons />} />
            ) : (
              <Empty />
            )}
          </div>
          <Toaster />
        </SettingsProvider>
      </TooltipProvider>
    </MotionConfig>
  );
}

import { useState } from 'react';
import { AnimatePresence, motion, MotionConfig } from 'motion/react';
import { LiveBars } from '@/features/notetaker/parts';
import { refreshLive, useLive } from '@/features/notetaker/live';
import { api } from '@/lib/api';

/**
 * The small capsule that stays on the right edge while a meeting records and the Notepad is
 * closed. Rust shows, hides and places the window; this only draws it and sends two requests.
 */
export function MeetingPill() {
  const live = useLive();
  const [stopping, setStopping] = useState(false);

  const open = () => {
    if (live) void api.notetaker.openNotepad(live.meeting_id);
  };
  const stop = async () => {
    if (!live || stopping) return;
    setStopping(true);
    const id = live.meeting_id;
    try {
      await api.notetaker.stop();
      // Show the note, so the saved recording and its summary are in view.
      await api.notetaker.openNotepad(id);
    } catch {
      // The Notepad reports the reason; open it so the user can act there.
      void api.notetaker.openNotepad(id);
    } finally {
      await refreshLive();
      setStopping(false);
    }
  };

  return (
    <MotionConfig reducedMotion="user">
      <div className="flex h-screen w-screen select-none items-center justify-center overflow-hidden">
        <AnimatePresence initial={false}>
          {live && (
            <motion.div
              key="pill"
              initial={{ opacity: 0, scale: 0.6 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.6 }}
              transition={{ type: 'spring', stiffness: 460, damping: 28, mass: 0.8 }}
              role="group"
              aria-label="Notetaker is recording"
              className="flex h-[68px] w-[32px] flex-col items-center justify-between rounded-full bg-[#0f0f0f] p-[5px] shadow-[0_2px_8px_rgb(0_0_0/0.35)] ring-1 ring-inset ring-white/15"
            >
              <button
                type="button"
                aria-label="Open the Notepad"
                title="Open Notepad"
                onClick={open}
                className="flex h-[30px] w-[22px] items-center justify-center rounded-full transition-colors hover:bg-white/[0.12]"
              >
                <LiveBars className="h-4" bars={4} />
              </button>
              <button
                type="button"
                aria-label="Stop Notetaker"
                title="Stop Notetaker"
                disabled={stopping}
                onClick={() => void stop()}
                className="flex size-[22px] items-center justify-center rounded-full bg-white transition-transform hover:scale-105 active:scale-95 disabled:opacity-60"
              >
                <span className="size-[8px] rounded-[2px] bg-[#0f0f0f]" />
              </button>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </MotionConfig>
  );
}

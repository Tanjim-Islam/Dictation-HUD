// Plays a meeting's recording from Rust in short windows, so an hours-long meeting never has
// to be decoded or held in memory at once. Web Audio, as in History: WebView2 refuses blob:
// sources for media elements.
import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { api, errorMessage } from '@/lib/api';

const RATE = 16_000;
const WINDOW_MS = 20_000;
/** Ask for the next window when less than this is queued. */
const AHEAD_S = 6;

export type MeetingPlayer = {
  playing: boolean;
  loading: boolean;
  /** Position on the meeting timeline, in ms. */
  position: number;
  play: (fromMs?: number) => void;
  pause: () => void;
  seek: (ms: number) => void;
  toggle: () => void;
};

export function toFloat(bytes: ArrayBuffer): Float32Array<ArrayBuffer> {
  const pcm = new Int16Array(bytes, 0, Math.floor(bytes.byteLength / 2));
  const out = new Float32Array(pcm.length);
  for (let i = 0; i < pcm.length; i++) out[i] = pcm[i] / 32768;
  return out;
}

export function useMeetingPlayer(id: string, totalMs: number): MeetingPlayer {
  const [playing, setPlaying] = useState(false);
  const [loading, setLoading] = useState(false);
  const [position, setPosition] = useState(0);
  const ctx = useRef<AudioContext | null>(null);
  const sources = useRef<AudioBufferSourceNode[]>([]);
  // One generation per play/seek; anything from an older one is ignored.
  const generation = useRef(0);
  // Timeline ms that corresponds to ctx time `anchorAt`.
  const anchorMs = useRef(0);
  const anchorAt = useRef(0);
  const queuedUntil = useRef(0);
  const fetchedMs = useRef(0);
  const fetching = useRef(false);
  const ended = useRef(false);
  const frame = useRef(0);
  const paused = useRef(0);
  const total = useRef(totalMs);
  total.current = totalMs;

  const halt = useCallback(() => {
    generation.current++;
    cancelAnimationFrame(frame.current);
    for (const node of sources.current) {
      node.onended = null;
      try {
        node.stop();
      } catch {
        // already stopped
      }
    }
    sources.current = [];
    fetching.current = false;
  }, []);

  const start = useCallback(
    (fromMs: number) => {
      halt();
      const run = generation.current;
      const from = Math.min(Math.max(0, fromMs), Math.max(0, total.current - 200));
      const audio = (ctx.current ??= new AudioContext());
      void audio.resume();
      anchorMs.current = from;
      fetchedMs.current = from;
      ended.current = false;
      queuedUntil.current = 0;
      paused.current = from;
      setPosition(from);
      setPlaying(true);
      setLoading(true);

      const finish = () => {
        halt();
        paused.current = 0;
        setPlaying(false);
        setLoading(false);
        setPosition(0);
      };

      const pump = async () => {
        if (fetching.current || ended.current || run !== generation.current) return;
        fetching.current = true;
        try {
          const bytes = await api.notetaker.audio(id, fetchedMs.current, WINDOW_MS);
          if (run !== generation.current) return;
          const samples = toFloat(bytes);
          if (samples.length === 0) {
            ended.current = true;
            if (queuedUntil.current === 0) finish();
            return;
          }
          const buffer = audio.createBuffer(1, samples.length, RATE);
          buffer.copyToChannel(samples, 0);
          const node = audio.createBufferSource();
          node.buffer = buffer;
          node.connect(audio.destination);
          const first = queuedUntil.current === 0;
          const at = first ? audio.currentTime + 0.06 : Math.max(queuedUntil.current, audio.currentTime);
          if (first) {
            anchorAt.current = at;
            setLoading(false);
          }
          node.start(at);
          queuedUntil.current = at + buffer.duration;
          fetchedMs.current += (samples.length / RATE) * 1000;
          if (fetchedMs.current >= total.current - 1) ended.current = true;
          sources.current.push(node);
          node.onended = () => {
            sources.current = sources.current.filter((n) => n !== node);
            if (run === generation.current && ended.current && sources.current.length === 0) finish();
          };
        } catch (e) {
          if (run !== generation.current) return;
          toast.error('Could not play the recording', { description: errorMessage(e) });
          finish();
        } finally {
          if (run === generation.current) fetching.current = false;
        }
      };

      const tick = () => {
        if (run !== generation.current) return;
        if (queuedUntil.current > 0) {
          const at = anchorMs.current + Math.max(0, audio.currentTime - anchorAt.current) * 1000;
          paused.current = Math.min(at, total.current);
          setPosition(paused.current);
          if (queuedUntil.current - audio.currentTime < AHEAD_S) void pump();
        }
        frame.current = requestAnimationFrame(tick);
      };
      void pump();
      frame.current = requestAnimationFrame(tick);
    },
    [halt, id],
  );

  const pause = useCallback(() => {
    halt();
    setPlaying(false);
    setLoading(false);
    setPosition(paused.current);
  }, [halt]);

  const seek = useCallback(
    (ms: number) => {
      const to = Math.min(Math.max(0, ms), total.current);
      if (generation.current > 0 && sources.current.length + Number(fetching.current) > 0) start(to);
      else {
        paused.current = to;
        setPosition(to);
      }
    },
    [start],
  );

  const play = useCallback((fromMs?: number) => start(fromMs ?? paused.current), [start]);
  const toggle = useCallback(() => (playing ? pause() : play()), [playing, pause, play]);

  // Another note, or leaving the view, ends playback.
  useEffect(
    () => () => {
      halt();
      void ctx.current?.close();
      ctx.current = null;
    },
    [halt, id],
  );

  return { playing, loading, position, play, pause, seek, toggle };
}

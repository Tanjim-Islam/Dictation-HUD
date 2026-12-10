import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { ArrowUp, Copy, RotateCcw, Square, Trash2, X } from 'lucide-react';
import { api, errorMessage, type MeetingMessage } from '@/lib/api';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Chat } from './hooks';
import { IconButton, Markdown } from './parts';

/** The question field. Enter sends, Shift + Enter adds a line. While an answer is being
 * written the button stops it. */
export function AskBar({
  chat,
  placeholder,
  onAsked,
  className,
  inputRef,
}: {
  chat: Chat;
  placeholder: string;
  /** Called once a question was accepted (to open the thread). */
  onAsked?: () => void;
  className?: string;
  inputRef?: React.RefObject<HTMLTextAreaElement>;
}) {
  const [text, setText] = useState('');
  const own = useRef<HTMLTextAreaElement>(null);
  const area = inputRef ?? own;
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 132)}px`;
  }, [text, area]);

  const send = async () => {
    const question = text.trim();
    if (!question || chat.busy) return;
    setText('');
    onAsked?.();
    if (!(await chat.ask(question))) setText(question);
  };

  return (
    <div className={cn('flex min-h-11 min-w-0 flex-1 items-end rounded-[22px] border border-border bg-card pl-4 pr-1.5 shadow-[0_1px_2px_rgb(0_0_0/0.04)] transition-colors focus-within:border-border-strong', className)}>
      <textarea
        ref={area}
        rows={1}
        value={text}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void send();
          }
        }}
        className="my-[10px] max-h-[132px] min-w-0 flex-1 resize-none bg-transparent text-[15px] leading-[22px] text-ink outline-none placeholder:text-ink-faint"
      />
      {chat.busy ? (
        <Tooltip content="Stop" side="top">
          <button type="button" aria-label="Stop answering" onClick={chat.stop} className="mb-1.5 ml-2 flex size-8 shrink-0 items-center justify-center rounded-full bg-ink text-panel transition-transform duration-150 hover:bg-ink/85 active:scale-95">
            <Square className="size-3 fill-current" strokeWidth={0} />
          </button>
        </Tooltip>
      ) : (
        <button
          type="button"
          aria-label="Ask"
          disabled={!text.trim()}
          onClick={() => void send()}
          className="mb-1.5 ml-2 flex size-8 shrink-0 items-center justify-center rounded-full bg-ink text-panel transition-[opacity,transform,background-color] duration-150 hover:bg-ink/85 active:scale-95 disabled:bg-surface-strong disabled:text-ink-faint"
        >
          <ArrowUp className="size-4" strokeWidth={2.2} />
        </button>
      )}
    </div>
  );
}

/** Ready-made questions. One click asks. The row scrolls sideways when it does not fit, and
 * fades at the edge that hides more. */
export function AskChips({ chat, chips, onAsked, className }: { chat: Chat; chips: string[]; onAsked?: () => void; className?: string }) {
  const row = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState({ left: false, right: false });
  useLayoutEffect(() => {
    const el = row.current;
    if (!el) return;
    const measure = () => {
      const left = el.scrollLeft > 2;
      const right = el.scrollWidth - el.clientWidth - el.scrollLeft > 2;
      setMore((m) => (m.left === left && m.right === right ? m : { left, right }));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    el.addEventListener('scroll', measure, { passive: true });
    return () => {
      observer.disconnect();
      el.removeEventListener('scroll', measure);
    };
  }, [chips]);
  const mask = more.left || more.right ? `linear-gradient(to right, ${more.left ? 'transparent, black 28px' : 'black'}, ${more.right ? 'black calc(100% - 28px), transparent' : 'black'})` : undefined;
  return (
    <div ref={row} style={{ maskImage: mask, WebkitMaskImage: mask }} className={cn('flex gap-1.5 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden', className)}>
      {chips.map((chip) => (
        <button
          key={chip}
          type="button"
          disabled={chat.busy}
          onClick={() => {
            onAsked?.();
            void chat.ask(chip);
          }}
          className="h-8 shrink-0 rounded-full border border-border bg-panel px-3 text-[13px] font-medium text-ink-muted transition-colors hover:border-border-strong hover:bg-surface hover:text-ink disabled:opacity-50"
        >
          {chip}
        </button>
      ))}
    </div>
  );
}

function Thinking() {
  return (
    <span className="inline-flex h-6 items-center gap-1" role="status" aria-label="Thinking">
      {[0, 1, 2].map((i) => (
        <span key={i} className="size-1.5 animate-pulse rounded-full bg-ink-faint" style={{ animationDelay: `${i * 160}ms` }} />
      ))}
    </span>
  );
}

function Answer({ message, meetingId, onRetry }: { message: MeetingMessage; meetingId: string | null; onRetry?: () => void }) {
  const copy = async () => {
    try {
      await api.notetaker.copy(meetingId, 'message', message.id);
      toast.success('Answer copied');
    } catch (e) {
      toast.error('Nothing copied', { description: errorMessage(e) });
    }
  };
  const streaming = message.status === 'streaming';
  if (message.status === 'failed') {
    return (
      <div className="rounded-xl bg-danger-soft px-3.5 py-2.5 text-[14px] leading-5 text-danger" role="alert">
        {message.content || 'The answer could not be written.'}
        {onRetry && (
          <button type="button" onClick={onRetry} className="ml-2 inline-flex items-center gap-1 font-semibold underline underline-offset-2">
            <RotateCcw className="size-3.5" /> Try again
          </button>
        )}
      </div>
    );
  }
  return (
    <div className="group/answer">
      {message.content ? <Markdown source={message.content} /> : streaming ? <Thinking /> : <p className="text-[14px] italic text-ink-muted">Stopped before an answer was written.</p>}
      {message.status === 'stopped' && message.content && <p className="mt-2 text-xs text-ink-muted">Stopped</p>}
      {!streaming && message.content && (
        <div className="mt-1.5 flex h-7 items-center gap-0.5 opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/answer:opacity-100">
          <Tooltip content="Copy answer">
            <IconButton label="Copy answer" className="size-7 [&_svg]:size-[15px]" onClick={() => void copy()}>
              <Copy strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
          {message.model && <span className="ml-1 max-w-[220px] truncate text-xs text-ink-muted">{message.model}</span>}
        </div>
      )}
    </div>
  );
}

/** The Ask conversation. Stays at the newest message while an answer streams in. */
export function ChatThread({ chat, meetingId, title, onClose, empty }: { chat: Chat; meetingId: string | null; title: string; onClose: () => void; empty: React.ReactNode }) {
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const last = chat.messages[chat.messages.length - 1];
  const tail = `${chat.messages.length}:${last?.content.length ?? 0}:${last?.status ?? ''}`;
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [tail]);
  useEffect(() => {
    pinned.current = true;
  }, [meetingId]);

  const retry = () => {
    const question = [...chat.messages].reverse().find((m) => m.role === 'user');
    if (question) void chat.ask(question.content);
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border">
        <h2 className="min-w-0 flex-1 truncate text-[15px] font-semibold">{title}</h2>
        {chat.messages.length > 0 && (
          <Tooltip content="Clear chat">
            <IconButton label="Clear chat" disabled={chat.busy} onClick={() => void chat.clear()}>
              <Trash2 strokeWidth={1.8} />
            </IconButton>
          </Tooltip>
        )}
        <Tooltip content="Close chat">
          <IconButton label="Close chat" onClick={onClose}>
            <X strokeWidth={1.8} />
          </IconButton>
        </Tooltip>
      </div>
      <div
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
        }}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-4 pr-1 pt-4"
        aria-live="polite"
      >
        {chat.loaded && chat.messages.length === 0 ? (
          <div className="pt-2 text-[14px] leading-6 text-ink-muted">{empty}</div>
        ) : (
          <div className="flex flex-col gap-4">
            {chat.messages.map((m, i) =>
              m.role === 'user' ? (
                <div key={m.id} className="flex justify-end">
                  <p className="max-w-[86%] select-text whitespace-pre-wrap break-words rounded-2xl rounded-br-md bg-surface-strong px-3.5 py-2 text-[15px] leading-[22px] text-ink">{m.content}</p>
                </div>
              ) : (
                <Answer key={m.id} message={m} meetingId={meetingId} onRetry={i === chat.messages.length - 1 && !chat.busy ? retry : undefined} />
              ),
            )}
          </div>
        )}
      </div>
    </div>
  );
}

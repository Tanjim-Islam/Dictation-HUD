// Small shared pieces of the Notetaker views.
import * as React from 'react';
import { cn } from '@/lib/utils';
import { useLevel, useLive, liveElapsed } from './live';
import { levelBars, markdown, timer, type Block, type Inline } from './model';

/** The small green bars that mean "recording". They follow the real level; with reduced motion
 * they hold still at the current loudness. */
export function LiveBars({ className, bars = 4 }: { className?: string; bars?: number }) {
  const level = useLevel();
  const [phase, setPhase] = React.useState(0);
  React.useEffect(() => {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const t = window.setInterval(() => setPhase((p) => p + 1), 120);
    return () => window.clearInterval(t);
  }, []);
  const heights = levelBars(level, bars, phase);
  return (
    <span className={cn('inline-flex h-3.5 items-center gap-[2px]', className)} aria-hidden>
      {heights.map((h, i) => (
        <span key={i} className="w-[2px] rounded-full bg-live transition-[height] duration-150 ease-out" style={{ height: `${Math.round(h * 100)}%` }} />
      ))}
    </span>
  );
}

/** Running time of the live recording. */
export function LiveTimer({ className }: { className?: string }) {
  const live = useLive();
  const level = useLevel();
  const [, tick] = React.useState(0);
  // Level events drive the clock; this only covers the moment before the first one.
  React.useEffect(() => {
    const t = window.setInterval(() => tick((n) => n + 1), 1000);
    return () => window.clearInterval(t);
  }, []);
  if (!live) return null;
  return <span className={cn('tabular-nums', className)}>{timer(liveElapsed(live, level))}</span>;
}

function Spans({ parts }: { parts: Inline[] }) {
  return (
    <>
      {parts.map((p, i) =>
        p.code ? (
          <code key={i} className="rounded bg-surface-strong px-1 py-px font-mono text-[0.9em]">
            {p.text}
          </code>
        ) : p.bold ? (
          <strong key={i} className="font-semibold text-ink">
            {p.text}
          </strong>
        ) : p.italic ? (
          <em key={i}>{p.text}</em>
        ) : (
          <React.Fragment key={i}>{p.text}</React.Fragment>
        ),
      )}
    </>
  );
}

function BlockView({ block }: { block: Block }) {
  switch (block.type) {
    case 'h':
      return (
        <h3 className="mt-6 text-[15px] font-semibold leading-6 text-ink first:mt-0">
          <Spans parts={block.inline} />
        </h3>
      );
    case 'ul':
      return (
        <ul className="mt-2 list-disc space-y-1.5 pl-5 marker:text-ink-faint">
          {block.items.map((item, i) => (
            <li key={i} className="pl-0.5">
              <Spans parts={item} />
            </li>
          ))}
        </ul>
      );
    case 'ol':
      return (
        <ol className="mt-2 list-decimal space-y-1.5 pl-5 marker:text-ink-faint">
          {block.items.map((item, i) => (
            <li key={i} className="pl-0.5">
              <Spans parts={item} />
            </li>
          ))}
        </ol>
      );
    case 'code':
      return <pre className="mt-3 overflow-x-auto rounded-lg bg-surface px-3 py-2.5 font-mono text-[13px] leading-5">{block.text}</pre>;
    default:
      return (
        <p className="mt-3 first:mt-0">
          <Spans parts={block.inline} />
        </p>
      );
  }
}

/** Renders model-written Markdown as React nodes. No HTML is ever injected. */
export const Markdown = React.memo(function Markdown({ source, className }: { source: string; className?: string }) {
  const blocks = React.useMemo(() => markdown(source), [source]);
  return (
    <div className={cn('select-text break-words text-[15px] leading-[24px] text-ink/90', className)}>
      {blocks.map((b, i) => (
        <BlockView key={i} block={b} />
      ))}
    </div>
  );
});

/** A quiet round icon button, as used on the transcript and summary strips. */
export const IconButton = React.forwardRef<HTMLButtonElement, React.ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean }>(
  ({ label, active, className, children, ...props }, ref) => (
    <button
      ref={ref}
      type="button"
      aria-label={label}
      className={cn(
        'flex size-8 shrink-0 items-center justify-center rounded-lg text-ink-muted transition-colors hover:bg-surface-strong hover:text-ink disabled:pointer-events-none disabled:opacity-40 [&_svg]:size-[17px]',
        active && 'bg-surface-strong text-ink',
        className,
      )}
      {...props}
    >
      {children}
    </button>
  ),
);
IconButton.displayName = 'IconButton';

/** Rounded chip under the title (date, folder). `dashed` marks an empty slot to fill. */
export const Chip = React.forwardRef<HTMLButtonElement, React.ButtonHTMLAttributes<HTMLButtonElement> & { dashed?: boolean; as?: 'button' | 'span' }>(
  ({ dashed, className, children, as = 'button', ...props }, ref) => {
    const cls = cn(
      'inline-flex h-7 max-w-full items-center gap-1.5 rounded-full border px-2.5 text-[13px] font-medium text-ink-muted [&_svg]:size-[14px] [&_svg]:shrink-0',
      dashed ? 'border-dashed border-border-strong' : 'border-border bg-surface/60',
      as === 'button' && 'transition-colors hover:border-border-strong hover:bg-surface-strong hover:text-ink',
      className,
    );
    if (as === 'span') return <span className={cls}>{children}</span>;
    return (
      <button ref={ref} type="button" className={cls} {...props}>
        {children}
      </button>
    );
  },
);
Chip.displayName = 'Chip';

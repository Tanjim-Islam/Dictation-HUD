import { motion, useIsPresent } from 'motion/react';
import type { LucideIcon } from 'lucide-react';
import { PanelLeft, Settings as SettingsIcon } from 'lucide-react';
import logoDark from '@/assets/logo-dark.png';
import logoLight from '@/assets/logo-light.png';
import { transition } from '@/lib/motion';
import { cn } from '@/lib/utils';
import { UpdateNotice } from '@/features/settings/UpdateNotice';
import { Tooltip } from '@/components/ui/tooltip';
import { IS_MAC } from '@/lib/platform';

export type NavItem = { id: string; label: string; icon: LucideIcon };

export function SidebarToggle({ expanded, onClick }: { expanded: boolean; onClick: () => void }) {
  return (
    <Tooltip content="Toggle sidebar">
      <button
        type="button"
        aria-label="Toggle sidebar"
        aria-expanded={expanded}
        aria-controls="main-sidebar"
        onClick={onClick}
        className="flex size-8 shrink-0 items-center justify-center rounded-lg text-ink/80 transition-colors hover:bg-surface-strong"
      >
        <PanelLeft className="size-[18px]" strokeWidth={1.6} />
      </button>
    </Tooltip>
  );
}

export function AppBrand() {
  return (
    <>
      <img src={logoDark} alt="" draggable={false} className="pointer-events-none h-[18px] w-auto dark:hidden" />
      <img src={logoLight} alt="" draggable={false} className="pointer-events-none hidden h-[18px] w-auto dark:block" />
      <span className="pointer-events-none whitespace-nowrap text-[19px] font-semibold tracking-[-0.01em]">Dictation HUD</span>
    </>
  );
}

function NavButton({ item, active, onClick }: { item: NavItem; active: boolean; onClick: () => void }) {
  const Icon = item.icon;
  return (
    <button
      type="button"
      onClick={onClick}
      id={item.id === 'settings' ? 'open-settings' : undefined}
      aria-label={item.label}
      title={item.label}
      aria-current={active ? 'page' : undefined}
      className={cn(
        'relative flex h-9 w-full items-center gap-3 rounded-lg px-3 text-left text-[15px] font-[550] transition-colors duration-150',
        active ? 'text-ink' : 'text-ink/85 hover:bg-surface-strong/70',
      )}
    >
      {active && <motion.span layoutId="nav-active" className="absolute inset-0 rounded-lg bg-surface-strong" transition={transition.layout} />}
      <Icon className="relative size-[18px] shrink-0" strokeWidth={2} />
      <span className="relative truncate max-md:sr-only">{item.label}</span>
    </button>
  );
}

export function Sidebar({
  items,
  active,
  onSelect,
  onOpenSettings,
  footer,
}: {
  items: NavItem[];
  active: string;
  onSelect: (id: string) => void;
  onOpenSettings: () => void;
  /** Shown above the Settings button (the recording card). */
  footer?: React.ReactNode;
}) {
  const present = useIsPresent();
  return (
    <aside
      id="main-sidebar"
      aria-hidden={present ? undefined : true}
      ref={(node) => { if (node) node.inert = !present; }}
      className="flex w-14 shrink-0 flex-col overflow-y-auto px-1 pb-2 md:w-[218px] md:px-3 md:pb-3"
    >
      {!IS_MAC && <div className="flex h-11 items-center gap-2 px-2 pb-1 max-md:[&>span]:sr-only"><AppBrand /></div>}
      <nav className="mt-4 flex flex-col gap-1" aria-label="Main">
        {items.map((item) => (
          <NavButton key={item.id} item={item} active={active === item.id} onClick={() => onSelect(item.id)} />
        ))}
      </nav>
      <div className="flex-1" />
      {footer}
      <UpdateNotice />
      <div className="flex flex-col gap-1 border-t border-border pt-3">
        <NavButton item={{ id: 'settings', label: 'Settings', icon: SettingsIcon }} active={false} onClick={onOpenSettings} />
      </div>
    </aside>
  );
}

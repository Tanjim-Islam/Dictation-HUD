import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Copy, Minus, Square, X } from 'lucide-react';
import { cn } from '@/lib/utils';
import { IS_MAC } from '@/lib/platform';
import { ThemeMenu } from './ThemeMenu';
import { AppBrand, SidebarToggle } from './Sidebar';

const inTauri = '__TAURI_INTERNALS__' in window;

function CaptionButton({ label, onClick, children, danger }: { label: string; onClick: () => void; children: React.ReactNode; danger?: boolean }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cn(
        'flex h-full w-[46px] items-center justify-center text-ink/80 transition-colors duration-100 [&_svg]:stroke-[1.5]',
        danger ? 'hover:bg-[#c42b1c] hover:text-white' : 'hover:bg-surface-strong',
      )}
    >
      {children}
    </button>
  );
}

function WindowButtons() {
  const [maximized, setMaximized] = useState(false);
  const win = inTauri ? getCurrentWindow() : null;

  useEffect(() => {
    if (!inTauri) return;
    const window = getCurrentWindow();
    const measure = () => window.isMaximized().then(setMaximized).catch(() => {});
    void measure();
    const unlisten = window.onResized(measure);
    return () => { void unlisten.then((stop) => stop()); };
  }, []);

  return (
    <div className="flex items-stretch">
      <CaptionButton label="Minimize" onClick={() => win?.minimize()}>
        <Minus className="size-4" />
      </CaptionButton>
      <CaptionButton label={maximized ? 'Restore' : 'Maximize'} onClick={() => win?.toggleMaximize()}>
        {maximized ? <Copy className="size-[13px] -scale-x-100" /> : <Square className="size-[13px]" />}
      </CaptionButton>
      <CaptionButton label="Close" danger onClick={() => win?.close()}>
        <X className="size-[17px]" />
      </CaptionButton>
    </div>
  );
}

export function TitleBar({ sidebarOpen, onToggleSidebar }: { sidebarOpen: boolean; onToggleSidebar: () => void }) {
  return (
    <header
      className={cn('flex shrink-0 select-none items-stretch', IS_MAC ? 'h-9' : 'h-[52px]')}
      data-tauri-drag-region
      onMouseDown={(event) => {
        if (IS_MAC && inTauri && event.button === 0 && event.detail === 1 && (event.target as Element).hasAttribute('data-tauri-drag-region')) {
          event.preventDefault();
          event.stopPropagation();
          void invoke('drag_main_toolbar');
        }
      }}
    >
      <div className={cn('flex items-center', IS_MAC ? 'gap-1 pl-4' : 'pl-3')} data-tauri-drag-region>
        {IS_MAC && <AppBrand />}
        <SidebarToggle expanded={sidebarOpen} onClick={onToggleSidebar} />
      </div>
      <div className="flex-1" data-tauri-drag-region />
      <div className="flex items-center pr-2" data-tauri-drag-region>
        <ThemeMenu />
      </div>
      {!IS_MAC && <WindowButtons />}
    </header>
  );
}

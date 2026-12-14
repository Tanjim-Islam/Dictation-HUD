import { cleanup, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { TooltipProvider } from '@/components/ui/tooltip';
import { Sidebar } from './Sidebar';
import { TitleBar } from './TitleBar';

const platform = vi.hoisted(() => ({ mac: false }));
vi.mock('@/lib/platform', () => ({ get IS_MAC() { return platform.mac; } }));
vi.mock('./ThemeMenu', () => ({ ThemeMenu: () => <button>Theme</button> }));
afterEach(cleanup);

function chrome(open: boolean) {
  const toggle = () => {};
  return (
    <TooltipProvider>
      <TitleBar sidebarOpen={open} onToggleSidebar={toggle} />
      {open && <Sidebar items={[]} active="" onSelect={toggle} onOpenSettings={toggle} />}
    </TooltipProvider>
  );
}

it('keeps the same Mac toggle beside the brand when the sidebar opens and closes', () => {
  platform.mac = true;
  const { rerender } = render(chrome(true));
  const toggle = screen.getByRole('button', { name: 'Toggle sidebar' });
  toggle.focus();
  for (const open of [true, false, true]) {
    rerender(chrome(open));
    const bar = within(screen.getByRole('banner'));
    expect(bar.getByText('Dictation HUD').nextElementSibling).toBe(toggle);
    expect(bar.getAllByRole('button')).toEqual([toggle, screen.getByText('Theme')]);
    expect(toggle.getAttribute('aria-expanded')).toBe(String(open));
    expect(document.activeElement).toBe(toggle);
  }
});

it('keeps the sidebar toggle and caption buttons in the Windows title bar', () => {
  platform.mac = false;
  render(chrome(true));
  const title = within(screen.getByRole('banner'));
  for (const name of ['Toggle sidebar', 'Theme', 'Minimize', 'Maximize', 'Close']) {
    expect(title.getByRole('button', { name })).toBeTruthy();
  }
  expect(within(screen.getByRole('complementary')).queryByRole('button', { name: 'Toggle sidebar' })).toBeNull();
});

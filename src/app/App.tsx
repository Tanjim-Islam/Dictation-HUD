import { useCallback, useEffect, useState } from 'react';
import { AnimatePresence, motion, MotionConfig } from 'motion/react';
import { listen } from '@tauri-apps/api/event';
import { BarChart3, BookA, History, NotebookPen, Scissors } from 'lucide-react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { Toaster } from '@/components/ui/toaster';
import { SettingsProvider } from '@/features/settings/SettingsContext';
import { useSettings } from '@/features/settings/settings-context';
import { useThemeSync } from '@/lib/theme';
import { SettingsDialog, type SettingsSectionId } from '@/features/settings/SettingsDialog';
import { checkForUpdates, startBackgroundChecks } from '@/features/settings/updater';
import { DraftEditorProvider } from '@/features/history/DraftEditorProvider';
import { HistoryPage } from '@/features/history/HistoryPage';
import { InsightsPage } from '@/features/insights/InsightsPage';
import { DictionaryPage } from '@/features/dictionary/DictionaryPage';
import { SnippetsPage } from '@/features/snippets/SnippetsPage';
import { LiveCard, NotetakerPage, type NoteRequest } from '@/features/notetaker/NotetakerPage';
import { api, onMeetingOpen } from '@/lib/api';
import { transition } from '@/lib/motion';
import { Sidebar, type NavItem } from './Sidebar';
import { TitleBar } from './TitleBar';

const NAV: NavItem[] = [
  { id: 'history', label: 'History', icon: History },
  { id: 'notetaker', label: 'Notetaker', icon: NotebookPen },
  { id: 'insights', label: 'Insights', icon: BarChart3 },
  { id: 'dictionary', label: 'Dictionary', icon: BookA },
  { id: 'snippets', label: 'Snippets', icon: Scissors },
];

const PAGES: Record<string, (go: (page: string) => void) => React.ReactNode> = {
  history: (go) => <HistoryPage onOpenInsights={() => go('insights')} />,
  insights: () => <InsightsPage />,
  dictionary: () => <DictionaryPage />,
  snippets: () => <SnippetsPage />,
};

const inTauri = '__TAURI_INTERNALS__' in window;

function ThemeSync() {
  useThemeSync(useSettings().settings?.theme);
  return null;
}

export function App() {
  const [page, setPage] = useState('history');
  const [sidebar, setSidebar] = useState(true);
  const toggleSidebar = () => setSidebar((open) => !open);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [section, setSection] = useState<SettingsSectionId>('general');
  const [noteRequest, setNoteRequest] = useState<NoteRequest | null>(null);

  // The Notepad window, the tray or the sidebar card asked for a note (or the notes list).
  const showNote = useCallback((id: string | null) => {
    setPage('notetaker');
    setNoteRequest((r) => ({ id, seq: (r?.seq ?? 0) + 1 }));
  }, []);
  useEffect(() => {
    const un = onMeetingOpen(showNote);
    return () => {
      void un.then((f) => f());
    };
  }, [showNote]);
  const openSettings = useCallback((target: SettingsSectionId) => {
    setSection(target);
    setSettingsOpen(true);
  }, []);

  // Look for updates in the background (shown above Settings in the sidebar).
  useEffect(() => {
    if (!('__TAURI_INTERNALS__' in window)) return;
    return startBackgroundChecks();
  }, []);

  // The tray can open a specific settings section.
  useEffect(() => {
    if (!('__TAURI_INTERNALS__' in window)) return;
    const un = listen<SettingsSectionId>('app://open-settings', (e) => {
      setSection(e.payload ?? 'general');
      setSettingsOpen(true);
    });
    const unCheck = listen('app://check-updates', () => void checkForUpdates());
    return () => {
      un.then((f) => f());
      unCheck.then((f) => f());
    };
  }, []);

  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={400}>
        <SettingsProvider>
          <DraftEditorProvider>
            <ThemeSync />
            <div className="flex h-full flex-col bg-frame">
              <TitleBar sidebarOpen={sidebar} onToggleSidebar={toggleSidebar} />
              <div className="flex min-h-0 flex-1">
                <AnimatePresence initial={false}>
                  {sidebar && (
                    <motion.div
                      key="sidebar"
                      initial={{ width: 0, opacity: 0 }}
                      animate={{ width: 218, opacity: 1 }}
                      exit={{ width: 0, opacity: 0 }}
                      transition={transition.base}
                      className="flex shrink-0 overflow-hidden max-md:max-w-14"
                    >
                      <Sidebar
                        items={NAV}
                        active={page}
                        onSelect={setPage}
                        onOpenSettings={() => setSettingsOpen(true)}
                        footer={<LiveCard onOpen={(id) => (inTauri ? void api.notetaker.openNotepad(id) : showNote(id))} />}
                      />
                    </motion.div>
                  )}
                </AnimatePresence>
                <main className="mb-3 mr-3 min-w-0 flex-1 overflow-hidden rounded-[20px] border border-border/60 bg-panel" style={{ marginLeft: sidebar ? 0 : 12 }}>
                  {/* The Notetaker lays out its own scrolling areas; the other pages scroll as one. */}
                  <div className={page === 'notetaker' ? 'h-full' : 'h-full overflow-y-auto px-4 pb-6 pt-6 md:px-10 md:pb-10 md:pt-12'}>
                    <AnimatePresence mode="wait" initial={false}>
                      <motion.div
                        key={page}
                        initial={{ opacity: 0, y: 6 }}
                        animate={{ opacity: 1, y: 0 }}
                        exit={{ opacity: 0, y: -4 }}
                        transition={transition.fast}
                        className={page === 'notetaker' ? 'h-full' : undefined}
                      >
                        {page === 'notetaker' ? <NotetakerPage request={noteRequest} onOpenSettings={() => openSettings('notetaker')} /> : PAGES[page]?.(setPage)}
                      </motion.div>
                    </AnimatePresence>
                  </div>
                </main>
              </div>
            </div>
            <SettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} section={section} onSectionChange={setSection} />
            <Toaster />
          </DraftEditorProvider>
        </SettingsProvider>
      </TooltipProvider>
    </MotionConfig>
  );
}

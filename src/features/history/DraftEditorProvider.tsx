import { useState, type ReactNode } from 'react';
import { DraftEditorContext, type DraftEdit } from './draft-editor';

export function DraftEditorProvider({ children }: { children: ReactNode }) {
  const state = useState<DraftEdit | null>(null);
  return <DraftEditorContext.Provider value={state}>{children}</DraftEditorContext.Provider>;
}

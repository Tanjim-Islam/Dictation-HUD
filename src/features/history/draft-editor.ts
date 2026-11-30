import { createContext } from 'react';

export interface DraftEdit { id: string; text: string; revision: number }

export const DraftEditorContext = createContext<readonly [DraftEdit | null, (edit: DraftEdit | null) => void] | null>(null);

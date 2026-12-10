import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { api, errorMessage, type ProvidersOverview } from '@/lib/api';

/** Speech and chat providers with their key state. A provider with a remote model catalog is
 * loaded twice: the cached list first, then a fresh one. */
export function useProviders(speechProvider?: string) {
  const [overview, setOverview] = useState<ProvidersOverview | null>(null);
  const [fetching, setFetching] = useState(false);
  const request = useRef(0);
  const reload = useCallback(async (force = false) => {
    const id = ++request.current;
    setFetching(true);
    try {
      const current = await api.providersOverview();
      if (id !== request.current) return;
      setOverview(current);
      if (current.stt.find((provider) => provider.id === speechProvider)?.remote_model_setting) {
        const fresh = await api.providersOverview(force);
        if (id === request.current) setOverview(fresh);
      }
    } catch (e) {
      if (id === request.current) toast.error('Could not load providers', { description: errorMessage(e) });
    } finally {
      if (id === request.current) setFetching(false);
    }
  }, [speechProvider]);
  useEffect(() => { void reload(); }, [reload]);
  return { overview, reload, fetching };
}

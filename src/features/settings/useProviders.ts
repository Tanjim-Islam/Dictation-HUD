import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { api, errorMessage, type ProvidersOverview } from '@/lib/api';
import { applyKeyStatus, readKeyStatus } from '@/lib/provider-catalog';
import { IS_MAC } from '@/lib/platform';

/** Speech and chat providers with their key state. A provider with a remote model catalog is
 * loaded twice: the cached list first, then a fresh one. On macOS the catalog loads without
 * touching the Keychain and the key state follows separately, so a Keychain prompt never
 * blocks the list. */
export function useProviders(speechProvider?: string) {
  const [overview, setOverview] = useState<ProvidersOverview | null>(null);
  const [fetching, setFetching] = useState(false);
  const request = useRef(0);
  const reload = useCallback(async (force = false) => {
    const id = ++request.current;
    setFetching(true);
    try {
      const catalog = IS_MAC ? api.providerCatalog : api.providersOverview;
      let current = await catalog();
      if (id !== request.current) return;
      setOverview(current);
      if (current.stt.find((provider) => provider.id === speechProvider)?.remote_model_setting) {
        current = await catalog(force);
        if (id !== request.current) return;
        setOverview(current);
      }
      if (IS_MAC) {
        void readKeyStatus().then((keys) => {
          if (request.current !== id) return;
          setOverview(applyKeyStatus(current, keys));
        }).catch((e) => {
          if (id === request.current) toast.error('Could not read provider key status', { description: errorMessage(e) });
        });
      }
    } catch (e) {
      if (id === request.current) toast.error('Could not load providers', { description: errorMessage(e) });
    } finally {
      if (id === request.current) setFetching(false);
    }
  }, [speechProvider]);
  useEffect(() => {
    const generation = request;
    void reload();
    return () => { ++generation.current; };
  }, [reload]);
  return { overview, reload, fetching };
}

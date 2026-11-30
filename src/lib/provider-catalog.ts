import { api, type KeySource, type ProvidersOverview } from './api';

let pendingKeyStatus: Promise<ProvidersOverview> | undefined;
export function readKeyStatus() {
  pendingKeyStatus ??= api.providersOverview().finally(() => { pendingKeyStatus = undefined; });
  return pendingKeyStatus;
}

function withKeyStatus<T extends { id: string; key_source: KeySource; configured: boolean }>(provider: T, statuses: T[]): T {
  const status = statuses.find((entry) => entry.id === provider.id);
  if (!status || provider.key_source !== 'pending') return provider;
  return { ...provider, key_source: status.key_source, configured: provider.id === 'custom' ? provider.configured : status.configured };
}

export function applyKeyStatus(catalog: ProvidersOverview, keys: ProvidersOverview): ProvidersOverview {
  return {
    ...catalog,
    stt: catalog.stt.map(p => withKeyStatus(p, keys.stt)),
    refine: catalog.refine.map(p => withKeyStatus(p, keys.refine)),
  };
}

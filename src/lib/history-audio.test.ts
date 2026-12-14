import { expect, it } from 'vitest';
import { api, setInvokeImpl } from './api';

it('decodes both native binary IPC and the WebKit JSON byte fallback', async () => {
  const original = new Uint8Array([82, 73, 70, 70]);
  for (const response of [original.buffer, [...original]]) {
    setInvokeImpl(async <T>() => response as T);
    const buffer = await api.history.audio('fixture');
    expect(buffer).toBeInstanceOf(ArrayBuffer);
    expect(new Uint8Array(buffer)).toEqual(original);
  }
});

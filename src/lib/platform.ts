export const IS_MAC = typeof navigator !== 'undefined' && /Mac/i.test(navigator.userAgent);
export const credentialStore = IS_MAC ? 'macOS Keychain' : 'Windows Credential Manager';

// UI presentation only; native permissions and IPC remain authoritative.
export const isMacOS = typeof navigator !== 'undefined' && /Mac/i.test(navigator.platform);

// In-app editing uses Command on macOS. Global recording chords are separate.
export const primaryModifier = isMacOS ? '⌘' : 'Ctrl';
export const primaryAria = isMacOS ? 'Meta' : 'Control';
export function hasPrimaryModifier(event: Pick<KeyboardEvent, 'ctrlKey' | 'metaKey'>) {
  return isMacOS ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

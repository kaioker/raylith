import { h } from './util';

const isTauri = '__TAURI_INTERNALS__' in window;
const isMac = /Mac/.test(navigator.platform);

/** A host or folder for a new window to pick (root '') or connect to. */
export interface OpenRequest {
  mode: 'ssh' | 'local';
  host: string;
  root: string;
}

/** Opens another Raylith window: a connect screen, or straight to `open`. */
export async function newWindow(open?: OpenRequest) {
  if (!isTauri) return void window.open(location.pathname, '_blank');
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('new_window', { open: open ? JSON.stringify(open) : null });
}

/** What this window was opened for, if anything (once). */
export async function takeOpen(): Promise<OpenRequest | null> {
  if (!isTauri) return null;
  const { invoke } = await import('@tauri-apps/api/core');
  const s = await invoke<string | null>('take_open');
  return s ? (JSON.parse(s) as OpenRequest) : null;
}

export const newWindowKeys = isMac ? '⌘⇧N' : 'Ctrl+Shift+N';

/** Cmd+Shift+N (Ctrl+Shift+N) anywhere: a new window. */
export function installNewWindowShortcut() {
  window.addEventListener('keydown', (e) => {
    if ((isMac ? e.metaKey : e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === 'n') {
      e.preventDefault();
      void newWindow();
    }
  });
}

/** Top bar button for a new window. */
export function newWindowButton(): HTMLElement {
  return h('button', {
    class: 'icon-btn top-btn',
    title: `New window (${newWindowKeys})`,
    onclick: () => void newWindow(),
    innerHTML:
      '<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.3" d="M2.5 4.5h8v8h-8z"/><path fill="none" stroke="currentColor" stroke-width="1.3" d="M5.5 4.5v-2h8v8h-3"/></svg>',
  });
}

/** True for a Cmd-click (Ctrl-click off the Mac): open in a new window. */
export const wantsNewWindow = (e: MouseEvent) => (isMac ? e.metaKey : e.ctrlKey);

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

/** Top bar button: disconnect this window and go back to the connect screen. */
export function disconnectButton(hasUnsaved: () => boolean, leaving: () => void): HTMLElement {
  return h('button', {
    class: 'icon-btn top-btn',
    title: 'Disconnect (back to hosts)',
    onclick: async () => {
      if (hasUnsaved() && !confirm('Some files have unsaved changes. Disconnect anyway?')) return;
      leaving();
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('disconnect').catch(() => {});
      location.reload(); // starts at the connect screen
    },
    innerHTML:
      '<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" d="M6.5 4.5H3.5v8h3M10 5.5l3 3-3 3M13 8.5H6.5"/></svg>',
  });
}

/** Opens an https link in the system browser. */
export async function openUrl(url: string) {
  if (!isTauri) return void window.open(url, '_blank', 'noopener');
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('open_url', { url });
}

/**
 * Minimize, maximize and close, drawn in the top bar on Linux and Windows,
 * where Raylith turns the system title bar off (macOS keeps its traffic lights).
 * Elsewhere, and in a browser, nothing.
 */
export function windowControls(): HTMLElement | null {
  if (!isTauri || isMac) return null;
  document.documentElement.classList.add('own-titlebar');
  const icon = (d: string) =>
    `<svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1"><path d="${d}"/></svg>`;
  const max = icon('M1.5 1.5h7v7h-7z');
  const restore = icon('M3 1.5h5.5V7M1.5 3h5.5v5.5H1.5z');
  const win = import('@tauri-apps/api/window').then((m) => m.getCurrentWindow());
  const btn = (title: string, svg: string, run: (w: Awaited<typeof win>) => Promise<void>, extra = '') => {
    const b = h('button', { class: `win-btn${extra}`, title, 'aria-label': title, onclick: () => void win.then(run) });
    b.innerHTML = svg;
    return b;
  };
  const maxBtn = btn('Maximize', max, (w) => w.toggleMaximize());
  // keep the maximize icon in step with the window, however it was resized
  const sync = async () => {
    const w = await win;
    const on = await w.isMaximized();
    maxBtn.innerHTML = on ? restore : max;
    maxBtn.title = on ? 'Restore' : 'Maximize';
  };
  void sync();
  void win.then((w) => w.onResized(() => void sync()));
  return h(
    'div',
    { class: 'win-controls' },
    btn('Minimize', icon('M1.5 5.5h7'), (w) => w.minimize()),
    maxBtn,
    btn('Close', icon('M1.5 1.5l7 7M8.5 1.5l-7 7'), (w) => w.close(), ' close'),
  );
}

/** Names the window after the server it's on (the taskbar, the Window menu, alt-tab). */
export async function setWindowTitle(title: string) {
  document.title = title;
  if (!isTauri) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().setTitle(title).catch(() => {});
}

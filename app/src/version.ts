import { h } from './util';

let cached: Promise<string | null> | null = null;

/** The app's version (YY.WW.NN, or "dev"); null outside the desktop app. */
export function appVersion(): Promise<string | null> {
  if (!('__TAURI_INTERNALS__' in window)) return Promise.resolve(null);
  cached ??= import('@tauri-apps/api/core')
    .then(({ invoke }) => invoke<string>('app_version'))
    .catch(() => null);
  return cached;
}

/** A small "v26.51.01" label for the top bar; fills in once known. */
export function versionLabel(): HTMLElement {
  const el = h('span', { class: 'brand-ver', 'data-tauri-drag-region': '' });
  void appVersion().then((v) => {
    if (!v) return;
    el.textContent = v === 'dev' ? 'dev' : `v${v}`;
    el.title = v === 'dev' ? 'Development build (not numbered)' : `Raylith Editor v${v}`;
  });
  return el;
}

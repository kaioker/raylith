import { h } from './util';

export interface Target {
  url: string; // ws://127.0.0.1:PORT/ws
  token: string;
  label: string; // shown in the title bar, also keys saved sessions
  root: string; // absolute project path on the host
}

const isTauri = '__TAURI_INTERNALS__' in window;

/**
 * Get a daemon to talk to.
 *  - In the Tauri app: ask Rust to start raylithd over SSH (or locally) and tunnel it.
 *  - In a plain browser (dev): read ?ws=...&token=... or ask for them.
 */
export function chooseTarget(root: HTMLElement): Promise<Target> {
  const q = new URLSearchParams(location.search);
  if (q.get('ws') && q.get('token')) {
    return Promise.resolve({ url: q.get('ws')!, token: q.get('token')!, label: q.get('ws')!, root: q.get('root') ?? '' });
  }

  return new Promise((resolve) => {
    const saved = JSON.parse(localStorage.getItem('raylith.connect') ?? '{}');
    const err = h('div', { class: 'connect-error' });
    const field = (label: string, input: HTMLElement, hint?: string) =>
      h('label', { class: 'field' }, h('span', {}, label), input, hint ? h('small', {}, hint) : null);

    const mode = h('select', {}, h('option', { value: 'ssh' }, 'SSH host'), h('option', { value: 'local' }, 'This computer'));
    mode.value = saved.mode ?? 'ssh';
    const host = h('input', { placeholder: 'user@devbox  or a Host from ~/.ssh/config', value: saved.host ?? '' });
    const folder = h('input', { placeholder: '~/code/myproject', value: saved.folder ?? '' });
    const daemon = h('input', { value: saved.daemon ?? '~/.local/bin/raylithd' });
    const wsUrl = h('input', { placeholder: 'ws://127.0.0.1:PORT/ws', value: saved.wsUrl ?? '' });
    const token = h('input', { placeholder: 'token printed by raylithd' });
    const sshFields = h('div', {}, field('Host', host), field('raylithd on the host', daemon, 'Path to the daemon binary on that machine'));
    const go = h('button', { class: 'btn primary', type: 'submit' }, 'Connect');

    const sync = () => (sshFields.hidden = mode.value !== 'ssh');
    mode.onchange = sync;
    sync();

    const form = h(
      'form',
      { class: 'connect' },
      h('h1', {}, 'Connect'),
      h('p', { class: 'muted' }, 'Claude Code, a file tree and an editor, on any machine you can SSH to.'),
      ...(isTauri
        ? [field('Where', mode), sshFields, field('Project folder', folder)]
        : [
            h('p', { class: 'muted' }, 'Browser dev mode: run raylithd yourself and paste what it prints.'),
            field('WebSocket URL', wsUrl),
            field('Token', token),
          ]),
      err,
      go,
    );
    form.onsubmit = async (e) => {
      e.preventDefault();
      err.textContent = '';
      go.disabled = true;
      go.textContent = 'Connecting…';
      try {
        let t: Target;
        if (isTauri) {
          const { invoke } = await import('@tauri-apps/api/core');
          localStorage.setItem('raylith.connect', JSON.stringify({ mode: mode.value, host: host.value, folder: folder.value, daemon: daemon.value }));
          const res = await invoke<{ url: string; token: string; root: string }>(
            mode.value === 'ssh' ? 'connect_ssh' : 'connect_local',
            mode.value === 'ssh' ? { host: host.value.trim(), root: folder.value.trim(), daemonPath: daemon.value.trim() } : { root: folder.value.trim() },
          );
          t = { ...res, label: mode.value === 'ssh' ? `${host.value.trim()}:${res.root}` : res.root };
        } else {
          localStorage.setItem('raylith.connect', JSON.stringify({ wsUrl: wsUrl.value }));
          t = { url: wsUrl.value.trim(), token: token.value.trim(), label: wsUrl.value.trim(), root: '' };
        }
        resolve(t);
      } catch (ex) {
        err.textContent = String(ex);
        go.disabled = false;
        go.textContent = 'Connect';
      }
    };
    root.replaceChildren(
      h(
        'div',
        { class: 'connect-wrap' },
        h('header', { class: 'topbar nav-top' }, h('div', { class: 'brand' }, h('span', { class: 'brand-mark' }), 'Raylith Editor')),
        h('div', { class: 'connect-body' }, form),
      ),
    );
  });
}

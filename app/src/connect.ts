import { h } from './util';

export interface Target {
  url: string; // ws://127.0.0.1:PORT/ws
  token: string;
  label: string; // shown in the title bar, also keys saved sessions
  root: string; // absolute project path on the host
}

const isTauri = '__TAURI_INTERNALS__' in window;

// From the ssh_hosts command: ~/.ssh/config, one group per Include'd file.
interface SshHost {
  alias: string;
  hostname?: string | null;
  user?: string | null;
  port?: string | null;
}
interface SshGroup {
  name: string;
  file: string;
  hosts: SshHost[];
}

const hostDetail = (x: SshHost) =>
  `${x.user ? x.user + '@' : ''}${x.hostname ?? (x.user ? x.alias : '')}${x.port && x.port !== '22' ? ':' + x.port : ''}`;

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

    // ---- SSH host list (Tauri only) -------------------------------------
    // Like VS Code's Remote-SSH list, grouped by the file each host comes from.
    // Click picks a host (and the folder last used on it), double-click connects.
    let groups: SshGroup[] = [];
    const collapsed = new Set<string>(JSON.parse(localStorage.getItem('raylith.collapsedGroups') ?? '[]'));
    const folders: Record<string, string> = JSON.parse(localStorage.getItem('raylith.folders') ?? '{}');
    const filter = h('input', { class: 'host-filter', placeholder: 'Filter hosts', spellcheck: 'false' });
    const hostList = h('div', { class: 'host-list' });
    const hostPanel = h('div', { class: 'hosts', hidden: true }, h('div', { class: 'hosts-head' }, h('span', {}, 'SSH hosts'), filter), hostList);

    const pick = (alias: string) => {
      host.value = alias;
      if (folders[alias]) folder.value = folders[alias];
      renderHosts();
      folder.focus();
    };
    const visible = () => {
      const q = filter.value.trim().toLowerCase();
      return groups
        .map((g) => ({ g, hosts: g.hosts.filter((x) => !q || [x.alias, x.hostname, x.user].some((v) => v?.toLowerCase().includes(q))) }))
        .filter((v) => v.hosts.length);
    };
    const renderHosts = () => {
      const q = filter.value.trim();
      const rows: HTMLElement[] = [];
      for (const { g, hosts } of visible()) {
        const open = !!q || !collapsed.has(g.file);
        rows.push(
          h(
            'button',
            {
              type: 'button',
              class: 'host-group',
              title: g.file,
              onclick: () => {
                collapsed.has(g.file) ? collapsed.delete(g.file) : collapsed.add(g.file);
                localStorage.setItem('raylith.collapsedGroups', JSON.stringify([...collapsed]));
                renderHosts();
              },
            },
            h('span', { class: 'caret' }, open ? '▾' : '▸'),
            h('span', { class: 'host-group-name' }, g.name),
            h('span', { class: 'count' }, String(hosts.length)),
          ),
        );
        if (!open) continue;
        for (const x of hosts) {
          const detail = hostDetail(x);
          rows.push(
            h(
              'button',
              {
                type: 'button',
                class: `host-row${x.alias === host.value.trim() ? ' selected' : ''}`,
                title: detail ? `${x.alias}  (${detail})` : x.alias,
                onclick: () => pick(x.alias),
                ondblclick: () => {
                  pick(x.alias);
                  form.requestSubmit();
                },
              },
              h('span', { class: 'host-alias' }, x.alias),
              detail ? h('span', { class: 'host-detail' }, detail) : null,
            ),
          );
        }
      }
      hostList.replaceChildren(...(rows.length ? rows : [h('div', { class: 'empty' }, q ? 'No matching hosts.' : 'No hosts in ~/.ssh/config.')]));
    };
    filter.oninput = renderHosts;
    filter.onkeydown = (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault(); // pick the first match instead of submitting
      const first = visible()[0]?.hosts[0];
      if (first) pick(first.alias);
    };
    host.addEventListener('input', renderHosts);

    const sync = () => {
      sshFields.hidden = mode.value !== 'ssh';
      hostPanel.hidden = mode.value !== 'ssh' || !groups.length;
      form.classList.toggle('with-hosts', !hostPanel.hidden);
    };
    mode.onchange = sync;

    const form = h(
      'form',
      { class: 'connect' },
      h('h1', {}, 'Connect'),
      h('p', { class: 'muted' }, 'Claude Code, a file tree and an editor, on any machine you can SSH to.'),
      h(
        'div',
        { class: 'connect-grid' },
        hostPanel,
        h(
          'div',
          { class: 'connect-fields' },
          ...(isTauri
            ? [field('Where', mode), sshFields, field('Project folder', folder)]
            : [
                h('p', { class: 'muted' }, 'Browser dev mode: run raylithd yourself and paste what it prints.'),
                field('WebSocket URL', wsUrl),
                field('Token', token),
              ]),
          err,
          go,
        ),
      ),
    );
    sync();
    if (isTauri) {
      import('@tauri-apps/api/core')
        .then(({ invoke }) => invoke<SshGroup[]>('ssh_hosts'))
        .then((g) => {
          groups = g;
          renderHosts();
          sync();
        })
        .catch((e) => console.warn('could not read ~/.ssh/config', e));
    }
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
          if (mode.value === 'ssh' && host.value.trim()) {
            folders[host.value.trim()] = folder.value.trim();
            localStorage.setItem('raylith.folders', JSON.stringify(folders));
          }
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

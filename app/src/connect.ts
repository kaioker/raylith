import { h } from './util';
import { newWindow, newWindowButton, newWindowKeys, setWindowTitle, takeOpen, wantsNewWindow, windowControls } from './windows';
import { versionLabel } from './version';

export interface Target {
  url: string; // ws://127.0.0.1:PORT/ws
  token: string;
  label: string; // shown in the title bar, also keys saved sessions
  server?: string; // the ssh host as picked ('' for this computer): names the window
  root: string; // absolute project path on the host
  openFile?: string; // a file to open once connected (relative to root)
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

/**
 * Autocomplete for a folder path: lists the folders in the part typed so far
 * (via the list_dirs command, on the SSH host or this computer) and filters by
 * the last segment, dot folders after the rest. Arrows move, Tab/Enter go into a
 * folder, Esc closes. Clicking an entry (or Enter on the first, "Use this
 * directory") only fills in the folder and closes the list: Connect connects.
 * Clicking the field again lists what's inside it.
 * One listing per folder is cached, so typing more letters costs nothing.
 */
function folderAutocomplete(input: HTMLInputElement, hostFor: () => string | null | undefined): HTMLElement {
  const menu = h('div', { class: 'ac-menu', hidden: true });
  const wrap = h('div', { class: 'ac' }, input, menu);
  const cache = new Map<string, Promise<string[]>>();
  let items: string[] = [];
  let active = -1;
  let seq = 0;
  let base = '';
  let timer: ReturnType<typeof setTimeout> | undefined;
  input.autocomplete = 'off';
  input.spellcheck = false;

  const split = (v: string) => {
    const i = Math.max(v.lastIndexOf('/'), v.lastIndexOf('\\'));
    return { dir: v.slice(0, i + 1), partial: v.slice(i + 1) };
  };
  const close = () => {
    menu.hidden = true;
    items = [];
    active = -1;
  };
  const render = (partial: string, note?: string) => {
    if (note) {
      menu.replaceChildren(h('div', { class: 'ac-note' }, note));
      menu.hidden = false;
      return;
    }
    if (!items.length) return close();
    menu.replaceChildren(
      ...items.map((name, i) =>
        i === 0
          ? h(
              'div',
              {
                class: `ac-item ac-use${i === active ? ' active' : ''}`,
                onmousedown: (e: Event) => {
                  e.preventDefault();
                  choose(0);
                },
              },
              h('span', { class: 'ac-use-label' }, 'Use this directory'),
              h('span', { class: 'ac-use-path' }, base || '~/'),
            )
          :
        h(
          'div',
          {
            class: `ac-item${i === active ? ' active' : ''}`,
            onmousedown: (e: Event) => {
              e.preventDefault(); // keep focus in the input
              choose(i);
            },
          },
          h('b', {}, name.slice(0, partial.length)),
          name.slice(partial.length) + '/',
        ),
      ),
    );
    menu.hidden = false;
    menu.querySelector('.active')?.scrollIntoView({ block: 'nearest' });
  };
  const update = async () => {
    const host = hostFor();
    if (host === undefined) return close(); // SSH mode with no host picked yet
    const v = input.value;
    if (v === '~') return close();
    const { dir, partial } = split(v);
    const key = `${host ?? ''}\0${dir}`;
    const mine = ++seq;
    let list = cache.get(key);
    if (!list) {
      const { invoke } = await import('@tauri-apps/api/core');
      list = invoke<string[]>('list_dirs', { host, dir });
      cache.set(key, list);
      list.catch(() => cache.delete(key));
      render(partial, host ? `Listing ${dir || '~/'} on ${host}…` : 'Listing…');
    }
    let names: string[];
    try {
      names = await list;
    } catch (e) {
      if (mine === seq) render(partial, String(e));
      return;
    }
    if (mine !== seq || document.activeElement !== input) return;
    const p = partial.toLowerCase();
    const dot = (n: string) => (n.startsWith('.') ? 1 : 0);
    let folders = names
      .filter((n) => n.toLowerCase().startsWith(p))
      .sort((a, b) => dot(a) - dot(b) || a.localeCompare(b, undefined, { sensitivity: 'base', numeric: true }))
      .slice(0, 300);
    if (folders.length === 1 && folders[0] === partial) folders = []; // already typed in full
    items = ['', ...folders]; // [0] = "Use this directory"
    // after a slash the folder itself is the likely pick; while typing a name, the match
    active = partial && folders.length ? 1 : 0;
    base = dir;
    render(partial);
  };
  const schedule = () => {
    clearTimeout(timer);
    timer = setTimeout(update, 120);
  };
  /** Fills in the entry and closes the list; connecting is the Connect button's job. */
  const choose = (i: number) => {
    // The list closes on mousedown, so the click that follows lands on whatever
    // was under it, often the field's own label, which would click the input and
    // reopen the list. Swallow that one click.
    const at = performance.now();
    const swallow = (e: Event) => {
      if (performance.now() - at < 1000) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener('click', swallow, { capture: true, once: true });
    input.value = i === 0 ? base || '~/' : base + items[i] + '/';
    input.setSelectionRange(input.value.length, input.value.length);
    clearTimeout(timer);
    close();
  };
  /** Keyboard: Tab or Enter on a folder goes into it and lists it. */
  const accept = (i: number) => {
    if (i === 0) return choose(0);
    input.value = base + items[i] + '/';
    input.dispatchEvent(new Event('input')); // lists the folder just entered
    input.setSelectionRange(input.value.length, input.value.length);
  };

  input.addEventListener('input', schedule);
  input.addEventListener('focus', schedule);
  input.addEventListener('blur', close);
  input.addEventListener('click', () => menu.hidden && update()); // reopen after a pick
  input.addEventListener('keydown', (e) => {
    const open = !menu.hidden && items.length > 0;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) return void update();
      active = (active + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
      render(split(input.value).partial);
    } else if ((e.key === 'Tab' || e.key === 'Enter') && open && active >= 0) {
      e.preventDefault();
      accept(active);
    } else if (e.key === 'Escape' && !menu.hidden) {
      e.preventDefault();
      close();
    }
  });
  return wrap;
}

/** A folder connected to before, on a host or this computer ("mount point"). */
interface Recent {
  mode: 'ssh' | 'local';
  host: string; // '' for this computer
  root: string; // absolute path, as raylithd resolved it
  at: number; // last connected, ms
}

const RECENT_KEY = 'raylith.recent';

function loadRecent(): Recent[] {
  const list: Recent[] = JSON.parse(localStorage.getItem(RECENT_KEY) ?? 'null') ?? [];
  if (!localStorage.getItem(RECENT_KEY)) {
    // first run: bring over the one folder remembered per host before this list existed
    const old: Record<string, string> = JSON.parse(localStorage.getItem('raylith.folders') ?? '{}');
    for (const [host, root] of Object.entries(old)) if (host && root) list.push({ mode: 'ssh', host, root, at: 0 });
  }
  // one entry per folder: /srv/site and /srv/site/ are the same place
  const out: Recent[] = [];
  for (const r of list.sort((a, b) => b.at - a.at)) {
    r.root = trimSlash(r.root);
    if (!out.some((x) => sameRecent(x, r))) out.push(r);
  }
  return out;
}

// keeps / and C:\\ as they are
const trimSlash = (p: string) => (p.length <= 1 || /^[A-Za-z]:[\\/]?$/.test(p) ? p : p.replace(/[\\/]+$/, '') || p.slice(0, 1));

function saveRecent(list: Recent[]) {
  localStorage.setItem(RECENT_KEY, JSON.stringify(list));
}

const sameRecent = (a: Recent, b: Recent) => a.mode === b.mode && a.host === b.host && a.root === b.root;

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
    const status = h('div', { class: 'connect-status' }); // install progress from connect_ssh
    const field = (label: string, input: HTMLElement, hint?: string) =>
      h('label', { class: 'field' }, h('span', {}, label), input, hint ? h('small', {}, hint) : null);

    // 'local' = This computer (the first row of the host list), else the Host field
    let mode: 'ssh' | 'local' = saved.mode === 'local' ? 'local' : 'ssh';
    const host = h('input', { placeholder: 'user@devbox, a Host from ~/.ssh/config, or pick one', value: mode === 'ssh' ? saved.host ?? '' : '' });
    const folder = h('input', { placeholder: '~/code/myproject', value: saved.folder ?? '' });
    const wsUrl = h('input', { placeholder: 'ws://127.0.0.1:PORT/ws', value: saved.wsUrl ?? '' });
    const token = h('input', { placeholder: 'token printed by raylithd' });
    const go = h('button', { class: 'btn primary', type: 'submit' }, 'Connect');

    // ---- host list (Tauri only) ------------------------------------------
    // This computer first, then ~/.ssh/config grouped by the file each host
    // comes from (like VS Code's Remote-SSH list). Under every host, the
    // folders connected to there before: click one to connect, × to forget it.
    // Click a host to pick it, double-click to connect to its last folder.
    let groups: SshGroup[] = [];
    let localId = ''; // you@this-machine, the address line under This computer
    let recent = loadRecent();
    const collapsed = new Set<string>(JSON.parse(localStorage.getItem('raylith.collapsedGroups') ?? '[]'));
    const folders: Record<string, string> = JSON.parse(localStorage.getItem('raylith.folders') ?? '{}');
    const filter = h('input', { class: 'host-filter', placeholder: 'Filter hosts and folders', spellcheck: 'false' });
    const hostList = h('div', { class: 'host-list' });
    // The gear: open the ssh config in Raylith itself, on this computer.
    const editConfig = async (file?: string) => {
      err.textContent = '';
      try {
        const { invoke } = await import('@tauri-apps/api/core');
        const c = await invoke<{ root: string; file: string }>('ssh_config_file', { file: file ?? null });
        const res = await invoke<{ url: string; token: string; root: string }>('connect_local', { root: c.root });
        window.removeEventListener('focus', loadHosts);
        resolve({ ...res, label: res.root, openFile: c.file });
      } catch (e) {
        err.textContent = String(e);
      }
    };
    const gear = (title: string, file?: string) =>
      h('button', {
        type: 'button',
        class: 'gear',
        title,
        innerHTML:
          '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path fill="currentColor" d="M9.1 1l.4 1.9c.4.1.8.3 1.1.5l1.7-1 1.3 1.3-1 1.7c.2.3.4.7.5 1.1L15 6.9v1.9l-1.9.4c-.1.4-.3.8-.5 1.1l1 1.7-1.3 1.3-1.7-1c-.3.2-.7.4-1.1.5L9.1 15H7.2l-.4-1.9c-.4-.1-.8-.3-1.1-.5l-1.7 1-1.3-1.3 1-1.7c-.2-.3-.4-.7-.5-1.1L1 8.8V6.9l1.9-.4c.1-.4.3-.8.5-1.1l-1-1.7 1.3-1.3 1.7 1c.3-.2.7-.4 1.1-.5L6.9 1h2.2zM8 5.5a2.4 2.4 0 1 0 0 4.8 2.4 2.4 0 0 0 0-4.8z"/></svg>',
        onclick: (e: Event) => {
          e.stopPropagation();
          void editConfig(file);
        },
      });
    const hostPanel = h(
      'div',
      { class: 'hosts' },
      h('div', { class: 'hosts-head' }, h('div', { class: 'hosts-title' }, h('span', {}, 'Hosts'), gear('Edit ~/.ssh/config')), filter),
      hostList,
    );

    // The folder belongs to the host: a new host brings its last folder, or none.
    const key = () => (mode === 'local' ? '' : host.value.trim());
    let folderHost = key();
    const hostChanged = () => {
      const k = key();
      if (k === folderHost) return;
      folderHost = k;
      const last = recent.find((r) => r.mode === mode && r.host === k);
      folder.value = last?.root ?? (k ? folders[k] : undefined) ?? '';
    };
    const pick = (m: 'ssh' | 'local', alias: string) => {
      mode = m;
      host.value = alias;
      hostChanged();
      renderHosts();
      folder.focus();
    };
    const connectTo = (r: Recent) => {
      mode = r.mode;
      host.value = r.host;
      folder.value = r.root;
      folderHost = key();
      renderHosts();
      form.requestSubmit();
    };
    const forget = (r: Recent) => {
      recent = recent.filter((x) => !sameRecent(x, r));
      saveRecent(recent);
      renderHosts();
    };

    const mountRows = (m: 'ssh' | 'local', alias: string, q: string) =>
      recent
        .filter((r) => r.mode === m && r.host === alias && (!q || r.root.toLowerCase().includes(q) || alias.toLowerCase().includes(q)))
        .map((r) => {
          const name = r.root.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || r.root;
          return h(
            'div',
            {
              class: `mount-row${m === 'local' ? ' local' : ''}`,
              role: 'button',
              tabindex: '0',
              title: `Connect to ${alias || 'this computer'}: ${r.root}\n${newWindowKeys.startsWith('⌘') ? '⌘' : 'Ctrl'}-click: in a new window`,
              onclick: (e: MouseEvent) => (wantsNewWindow(e) ? void newWindow({ mode: r.mode, host: r.host, root: r.root }) : connectTo(r)),
              onkeydown: (e: KeyboardEvent) => {
                if (e.key === 'Enter') connectTo(r);
              },
            },
            h('span', { class: 'mount-name' }, name),
            h('span', { class: 'mount-path' }, r.root),
            h(
              'button',
              {
                type: 'button',
                class: 'mount-forget',
                title: 'Forget this folder (nothing on the host is touched)',
                onclick: (e: Event) => {
                  e.stopPropagation();
                  forget(r);
                },
              },
              '×',
            ),
          );
        });

    const hostRow = (m: 'ssh' | 'local', alias: string, label: string, detail: string, q: string): HTMLElement[] => {
      const mounts = mountRows(m, alias, q);
      const hit = !q || label.toLowerCase().includes(q) || detail.toLowerCase().includes(q) || mounts.length > 0;
      if (!hit) return [];
      const selected = mode === m && (m === 'local' || alias === host.value.trim());
      return [
        h(
          'button',
          {
            type: 'button',
            class: `host-row${m === 'local' ? ' local' : ''}${selected ? ' selected' : ''}`,
            title: detail ? `${label}  (${detail})` : label,
            onclick: (e: MouseEvent) => (wantsNewWindow(e) ? void newWindow({ mode: m, host: alias, root: '' }) : pick(m, alias)),
            ondblclick: (e: MouseEvent) => {
              if (wantsNewWindow(e)) return;
              pick(m, alias);
              form.requestSubmit();
            },
          },
          h('span', { class: 'host-alias' }, label),
          detail ? h('span', { class: 'host-detail' }, detail) : null,
        ),
        ...mounts,
      ];
    };

    const renderHosts = () => {
      const q = filter.value.trim().toLowerCase();
      const rows: HTMLElement[] = [];
      const listed = new Set<string>();
      // This computer comes first, in a group of its own, laid out like any ssh host
      const section = (name: string, file: string | null, hosts: { alias: string; detail: string }[], m: 'ssh' | 'local' = 'ssh') => {
        const inner = hosts.flatMap((x) => hostRow(m, x.alias, m === 'local' ? 'This computer' : x.alias, x.detail, q));
        if (!inner.length) return;
        const id = file ?? name;
        const open = !!q || !collapsed.has(id);
        rows.push(
          h(
            'div',
            {
              class: 'host-group',
              role: 'button',
              tabindex: '0',
              title: file ?? name,
              onclick: () => {
                collapsed.has(id) ? collapsed.delete(id) : collapsed.add(id);
                localStorage.setItem('raylith.collapsedGroups', JSON.stringify([...collapsed]));
                renderHosts();
              },
            },
            h('span', { class: 'caret' }, open ? '▾' : '▸'),
            h('span', { class: 'host-group-name' }, name),
            h('span', { class: 'count' }, String(hosts.length)),
            file ? gear(`Edit ${file}`, file) : null,
          ),
        );
        if (open) rows.push(...inner);
      };
      section('Local', null, [{ alias: '', detail: localId }], 'local');
      for (const g of groups) {
        g.hosts.forEach((x) => listed.add(x.alias));
        section(g.name, g.file, g.hosts.map((x) => ({ alias: x.alias, detail: hostDetail(x) })));
      }
      // hosts typed by hand (not in ~/.ssh/config) that have folders
      const others = [...new Set(recent.filter((r) => r.mode === 'ssh' && !listed.has(r.host)).map((r) => r.host))];
      if (others.length) section('Other hosts', null, others.map((alias) => ({ alias, detail: '' })));
      hostList.replaceChildren(...(rows.length ? rows : [h('div', { class: 'empty' }, 'No matching hosts.')]));
    };
    filter.oninput = renderHosts;
    filter.onkeydown = (e) => {
      if (e.key !== 'Enter') return;
      e.preventDefault(); // pick the first match instead of submitting
      const first = hostList.querySelector<HTMLElement>('.host-row, .mount-row');
      first?.click();
    };
    host.addEventListener('input', () => {
      if (mode === 'local' && host.value.trim()) mode = 'ssh'; // typing a host leaves This computer
      renderHosts();
    });
    host.addEventListener('change', hostChanged);

    const form = h(
      'form',
      { class: `connect${isTauri ? ' with-hosts' : ''}` },
      h('h1', {}, 'Connect'),
      h('p', { class: 'muted' }, 'Claude Code, a file tree and an editor, on any machine you can SSH to.'),
      h(
        'div',
        { class: 'connect-grid' },
        isTauri ? hostPanel : null,
        h(
          'div',
          { class: 'connect-fields' },
          ...(isTauri
            ? [
                // raylithd is installed and updated in <project>/.raylith automatically
                field('Host', host, 'Empty with This computer picked: runs here'),
                field(
                  'Project folder',
                  // null = this computer; undefined = SSH with no host yet (no listing)
                  folderAutocomplete(
                    folder,
                    () => (mode === 'ssh' ? host.value.trim() || undefined : null),
                  ),
                  'Type to browse folders on the host',
                ),
              ]
            : [
                h('p', { class: 'muted' }, 'Browser dev mode: run raylithd yourself and paste what it prints.'),
                field('WebSocket URL', wsUrl),
                field('Token', token),
              ]),
          err,
          go,
          status,
        ),
      ),
    );
    const loadHosts = () =>
      import('@tauri-apps/api/core')
        .then(({ invoke }) => {
          void invoke<string>('local_identity').then((id) => {
            localId = id;
            renderHosts();
          });
          return invoke<SshGroup[]>('ssh_hosts');
        })
        .then((g) => {
          groups = g;
          renderHosts();
        })
        .catch((e) => console.warn('could not read ~/.ssh/config', e));
    if (isTauri) {
      renderHosts();
      void loadHosts();
      // opened with Cmd-click on a host or folder: pick it, or connect right away
      void takeOpen().then((o) => {
        if (!o) return;
        if (o.root) connectTo({ ...o, at: 0 });
        else pick(o.mode, o.host);
      });
      // back from editing ~/.ssh/config: pick up the changes
      window.addEventListener('focus', loadHosts);
    }
    let stopProgress: (() => void) | null = null;
    form.onsubmit = async (e) => {
      e.preventDefault();
      err.textContent = '';
      go.disabled = true;
      go.textContent = 'Connecting…';
      try {
        let t: Target;
        if (isTauri) {
          const { invoke } = await import('@tauri-apps/api/core');
          const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
          // only this window's connect (other windows may be connecting too)
          stopProgress = await getCurrentWebviewWindow().listen<string>('connect-progress', (ev) => (status.textContent = ev.payload));
          if (mode === 'ssh' && !host.value.trim()) throw new Error('Pick a host, or This computer.');
          localStorage.setItem('raylith.connect', JSON.stringify({ mode, host: host.value, folder: folder.value }));
          const res = await invoke<{ url: string; token: string; root: string }>(
            mode === 'ssh' ? 'connect_ssh' : 'connect_local',
            mode === 'ssh' ? { host: host.value.trim(), root: folder.value.trim() } : { root: folder.value.trim() },
          );
          const r: Recent = { mode, host: mode === 'ssh' ? host.value.trim() : '', root: trimSlash(res.root), at: Date.now() };
          saveRecent([r, ...loadRecent().filter((x) => !sameRecent(x, r))].slice(0, 100));
          t = { ...res, label: mode === 'ssh' ? `${host.value.trim()}:${res.root}` : res.root, server: mode === 'ssh' ? host.value.trim() : '' };
          window.removeEventListener('focus', loadHosts);
        } else {
          localStorage.setItem('raylith.connect', JSON.stringify({ wsUrl: wsUrl.value }));
          t = { url: wsUrl.value.trim(), token: token.value.trim(), label: wsUrl.value.trim(), root: '' };
        }
        resolve(t);
      } catch (ex) {
        err.textContent = ex instanceof Error ? ex.message : String(ex);
        go.disabled = false;
        go.textContent = 'Connect';
      } finally {
        stopProgress?.();
        stopProgress = null;
        status.textContent = '';
      }
    };
    void setWindowTitle('Raylith Editor'); // a disconnected window drops its server's name
    root.replaceChildren(
      h(
        'div',
        { class: 'connect-wrap' },
        h(
          'header',
          { class: 'topbar nav-top', 'data-tauri-drag-region': '' },
          h('div', { class: 'brand', 'data-tauri-drag-region': '' }, 'Raylith Editor', versionLabel()),
          h('span', { class: 'spacer', 'data-tauri-drag-region': '' }),
          isTauri ? newWindowButton() : null,
          windowControls(),
        ),
        h('div', { class: 'connect-body' }, form),
      ),
    );
  });
}

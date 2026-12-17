import { fileIcon, folderIcon } from './icons';
import type { Rpc } from './rpc';
import { copy } from './tree';
import { basename, h } from './util';

// Inspect: a panel with everything raylithd can tell about a file or folder on
// the host: size, lines, type, dates, permissions, link target and git state.

interface Stat {
  path: string;
  abs: string;
  dir: boolean;
  size: number;
  modified: number;
  created?: number;
  mode: string;
  octal: string;
  owner?: string;
  group?: string;
  link?: string;
  mime?: string;
  binary: boolean;
  lines?: number;
  encoding?: string;
  eol?: string;
  files?: number;
  folders?: number;
  partial?: boolean;
  git?: { status?: string; tracked: boolean; commit?: string; author?: string; when?: number; subject?: string; branch?: string };
}

export interface InspectHooks {
  open(path: string): void;
  mention(paths: string[]): void;
}

export async function inspect(rpc: Rpc, path: string, hooks: InspectHooks) {
  document.querySelector('.inspect-scrim')?.remove();
  const body = h('div', { class: 'inspect-body' }, h('div', { class: 'inspect-loading' }, 'Reading…'));
  const panel = h('div', { class: 'inspect', role: 'dialog', 'aria-label': `Inspect ${path}` }, body);
  const scrim = h('div', { class: 'inspect-scrim' }, panel);
  const close = () => {
    scrim.remove();
    window.removeEventListener('keydown', onKey, true);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.stopPropagation();
      close();
    }
  };
  scrim.addEventListener('mousedown', (e) => e.target === scrim && close());
  window.addEventListener('keydown', onKey, true);
  document.body.append(scrim);

  let s: Stat;
  try {
    s = await rpc.call<Stat>('fs.stat', { path });
  } catch (e) {
    body.replaceChildren(h('div', { class: 'inspect-error' }, String(e)));
    return;
  }

  const name = basename(s.path) || basename(s.abs);
  const rows: [string, Node | string | null | undefined][] = [];
  const add = (k: string, v: Node | string | null | undefined | false) => v && rows.push([k, v]);
  const section = (title: string) => rows.push([`§${title}`, null]);

  add('Kind', kindOf(s));
  if (s.dir) {
    add('Contains', `${count(s.files ?? 0, 'file')}, ${count(s.folders ?? 0, 'folder')}${s.partial ? ' (stopped counting)' : ''}`);
    add('Size', `${bytes(s.size)}${s.partial ? '+' : ''}`);
  } else {
    add('Size', s.size >= 1024 ? `${bytes(s.size)} (${s.size.toLocaleString()} bytes)` : bytes(s.size));
    if (s.lines !== undefined) add('Lines', s.lines.toLocaleString());
    if (!s.binary && s.encoding) add('Encoding', [s.encoding, s.eol].filter(Boolean).join(' · '));
    if (s.mime) add('Content type', s.mime);
  }
  if (s.link) add('Symlink to', mono(s.link));

  section('Dates');
  add('Modified', when(s.modified));
  if (s.created) add('Created', when(s.created));

  section('Permissions');
  add('Mode', mono(`${s.mode}  ${s.octal}`));
  if (s.owner) add('Owner', `${s.owner}${s.group ? ` : ${s.group}` : ''}`);

  if (s.git) {
    section('Git');
    add('Status', gitStatus(s.git.status, s.git.tracked));
    if (s.git.commit) {
      add('Last commit', h('span', {}, mono(s.git.commit), ` ${s.git.subject ?? ''}`));
      add('By', `${s.git.author ?? ''}${s.git.when ? `, ${when(s.git.when)}` : ''}`);
    }
    if (s.git.branch) add('Branch', mono(s.git.branch));
  }

  section('Location');
  add('Path', mono(s.path || '.'));
  add('On host', mono(s.abs));

  const table = h('div', { class: 'inspect-grid' });
  for (const [k, v] of rows) {
    if (k.startsWith('§')) table.append(h('div', { class: 'inspect-section' }, k.slice(1)));
    else table.append(h('div', { class: 'inspect-k' }, k), h('div', { class: 'inspect-v' }, v!));
  }

  const actions = h(
    'div',
    { class: 'inspect-actions' },
    !s.dir ? h('button', { class: 'btn primary', onclick: () => (close(), hooks.open(s.path)) }, 'Open') : null,
    h('button', { class: 'btn', onclick: () => (close(), hooks.mention([s.path + (s.dir ? '/' : '')])) }, 'Add to Claude'),
    h('button', { class: 'btn', onclick: (e: MouseEvent) => flash(e, () => copy(s.abs)) }, 'Copy Path'),
    h('span', { class: 'spacer' }),
    h('button', { class: 'btn', onclick: close }, 'Close'),
  );

  body.replaceChildren(
    h('div', { class: 'inspect-head' }, h('span', { class: 'inspect-icon' }, s.dir ? folderIcon(false) : fileIcon(name)), h('div', {}, h('div', { class: 'inspect-name' }, name), h('div', { class: 'inspect-sub' }, s.path ? s.path : 'Project folder'))),
    table,
    actions,
  );
  (actions.querySelector('.btn') as HTMLElement | null)?.focus();
}

function kindOf(s: Stat) {
  if (s.dir) return s.link ? 'Folder (symlink)' : 'Folder';
  if (s.link) return 'Symlink';
  if (s.binary) return s.mime && s.mime !== 'application/octet-stream' ? `Binary (${s.mime.split(';')[0]})` : 'Binary file';
  const ext = s.path.includes('.') ? s.path.slice(s.path.lastIndexOf('.') + 1).toUpperCase() : '';
  return ext ? `${ext} text file` : 'Text file';
}

function gitStatus(st: string | undefined, tracked: boolean) {
  if (st === '!!') return 'Ignored';
  if (st === '??') return 'Untracked';
  if (!st) return tracked ? 'Unchanged' : 'Not in git';
  const word: Record<string, string> = { M: 'modified', A: 'added', D: 'deleted', R: 'renamed', C: 'copied', U: 'conflicted', T: 'type changed' };
  const parts: string[] = [];
  if (st[0] !== ' ') parts.push(`${word[st[0]] ?? st[0]} (staged)`);
  if (st[1] !== ' ') parts.push(word[st[1]] ?? st[1]);
  const text = parts.join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function mono(t: string) {
  return h('code', { class: 'inspect-mono' }, t);
}

function count(n: number, word: string) {
  return `${n.toLocaleString()} ${word}${n === 1 ? '' : 's'}`;
}

export function bytes(n: number) {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

function when(ms: number) {
  const d = new Date(ms);
  const ago = (Date.now() - ms) / 1000;
  const rel =
    ago < 60 ? 'just now' : ago < 3600 ? `${Math.round(ago / 60)} min ago` : ago < 86400 ? `${Math.round(ago / 3600)} h ago` : ago < 86400 * 30 ? `${Math.round(ago / 86400)} days ago` : '';
  const abs = d.toLocaleString(undefined, { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  return rel ? `${abs} (${rel})` : abs;
}

function flash(e: MouseEvent, fn: () => void) {
  fn();
  const b = e.currentTarget as HTMLElement;
  const t = b.textContent;
  b.textContent = 'Copied';
  setTimeout(() => (b.textContent = t), 1200);
}

import type { Rpc } from './rpc';
import { basename, dirname, h } from './util';

export interface Commit {
  hash: string;
  parents: string[];
  author: string;
  time: number;
  refs: string[];
  subject: string;
}

interface Detail {
  author: string;
  time: number;
  message: string;
  parent: string;
  files: { status: string; path: string; old: string }[];
}

export interface Row {
  c: Commit;
  col: number; // the commit's lane
  before: (string | null)[]; // what each lane waits for above this row
  after: (string | null)[]; // ... and below it
}

/**
 * Lays commits (newest first, topological) out in lanes: each lane holds the
 * commit it is waiting for. A commit takes the lane waiting for it (or a free
 * one when it's a branch tip), hands it to its first parent, and opens lanes
 * for other parents (merges); lanes waiting for the same commit join it.
 */
export function layout(commits: Commit[]): Row[] {
  let lanes: (string | null)[] = [];
  const rows: Row[] = [];
  for (const c of commits) {
    let col = lanes.indexOf(c.hash);
    if (col < 0) {
      col = lanes.indexOf(null);
      if (col < 0) col = lanes.length;
    }
    const before = lanes.slice();
    const next = lanes.slice();
    while (next.length <= col) next.push(null);
    for (let i = 0; i < next.length; i++) if (next[i] === c.hash) next[i] = null;
    const [first, ...rest] = c.parents;
    if (first !== undefined) {
      const k = next.indexOf(first);
      if (k >= 0 && k < col) next[col] = null; // a lane to the left already leads there: join it
      else {
        if (k >= 0) next[k] = null; // one to the right does: it moves over to this lane
        next[col] = first;
      }
    }
    for (const p of rest) {
      if (next.includes(p)) continue;
      let k = next.indexOf(null);
      if (k < 0 || k === col) k = next.indexOf(null, col + 1);
      if (k < 0) k = next.length;
      next[k] = p;
    }
    while (next.length && next[next.length - 1] === null) next.pop();
    rows.push({ c, col, before, after: next });
    lanes = next;
  }
  return rows;
}

const LANE = 12; // px between lanes
const ROW = 24;
const MAX_LANES = 12;
const COLORS = ['#008782', '#d97706', '#7c5cff', '#e0533f', '#2f9e44', '#1c7ed6', '#c2255c', '#9c6644'];
const color = (i: number) => COLORS[i % COLORS.length];
const x = (i: number) => LANE / 2 + 2 + Math.min(i, MAX_LANES - 1) * LANE;

const NS = 'http://www.w3.org/2000/svg';
function svg(tag: string, attrs: Record<string, string | number>) {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  return e;
}
const curve = (x1: number, y1: number, x2: number, y2: number) =>
  x1 === x2 ? `M${x1} ${y1}V${y2}` : `M${x1} ${y1}C${x1} ${(y1 + y2) / 2} ${x2} ${(y1 + y2) / 2} ${x2} ${y2}`;

function graph(r: Row, width: number, head: boolean) {
  const g = svg('svg', { width, height: ROW, class: 'hist-graph' });
  const mid = ROW / 2;
  const line = (d: string, i: number) => g.append(svg('path', { d, stroke: color(i), 'stroke-width': 2, fill: 'none' }));
  r.before.forEach((h, i) => {
    if (h === null) return;
    if (h === r.c.hash) line(curve(x(i), 0, x(r.col), mid), i);
    else {
      const j = r.after.indexOf(h);
      if (j >= 0) line(curve(x(i), 0, x(j), ROW), j);
    }
  });
  for (const p of r.c.parents) {
    const k = r.after.indexOf(p);
    if (k >= 0) line(curve(x(r.col), mid, x(k), ROW), k);
  }
  const dot = svg('circle', { cx: x(r.col), cy: mid, r: head ? 5 : 4, fill: head ? 'var(--surface)' : color(r.col), stroke: color(r.col), 'stroke-width': 2 });
  g.append(dot);
  return g;
}

function ago(t: number) {
  const s = Date.now() / 1000 - t;
  if (s < 3600) return `${Math.max(1, Math.round(s / 60))}m`;
  if (s < 86400) return `${Math.round(s / 3600)}h`;
  if (s < 86400 * 7) return `${Math.round(s / 86400)}d`;
  const d = new Date(t * 1000);
  return d.toLocaleDateString([], d.getFullYear() === new Date().getFullYear() ? { month: 'short', day: 'numeric' } : { year: 'numeric', month: 'short' });
}

function refBadge(ref: string) {
  if (ref.startsWith('HEAD -> ')) return h('span', { class: 'ref head', title: 'Current branch' }, ref.slice(8));
  if (ref === 'HEAD') return h('span', { class: 'ref head', title: 'Detached HEAD' }, 'HEAD');
  if (ref.startsWith('tag: ')) return h('span', { class: 'ref tag', title: 'Tag' }, ref.slice(5));
  if (ref.includes('/')) return h('span', { class: 'ref remote', title: 'Remote branch' }, ref);
  return h('span', { class: 'ref', title: 'Branch' }, ref);
}

const labels: Record<string, string> = { M: 'modified', A: 'added', D: 'deleted', R: 'renamed', C: 'copied', T: 'type changed' };

/** The History tab: every branch's commits as a graph; click one for its files. */
export class History {
  private list = h('div', { class: 'hist-list' });
  private detail = h('div', { class: 'hist-detail', hidden: true });
  private limit = 300;
  private selected = '';
  private loaded = false;

  /** The graph goes in `el`; a clicked commit's details in `detailEl` (pinned under the list). */
  constructor(private rpc: Rpc, el: HTMLElement, detailEl: HTMLElement, private onDiff: (path: string, parent: string, hash: string, old: string) => void) {
    el.replaceChildren(this.list);
    detailEl.replaceChildren(this.detail);
  }

  /** Loads the graph if it's showing (or when `force`). */
  async refresh(force = false) {
    if (!force && !this.list.isConnected) return;
    if (!force && this.list.offsetParent === null && this.loaded) return; // hidden: next show reloads
    let res: { commits: Commit[]; head: string };
    try {
      res = await this.rpc.call('git.log', { limit: this.limit });
    } catch (e) {
      this.list.replaceChildren(h('div', { class: 'empty' }, String((e as Error).message ?? e)));
      return;
    }
    this.loaded = true;
    if (!res.commits.length) {
      this.list.replaceChildren(h('div', { class: 'empty' }, 'No commits yet. Once there are some, every branch shows here as a graph.'));
      this.detail.hidden = true;
      return;
    }
    const rows = layout(res.commits);
    const lanes = Math.min(MAX_LANES, Math.max(1, ...rows.map((r) => Math.max(r.before.length, r.after.length, r.col + 1))));
    const width = lanes * LANE + 4;
    const scroll = this.list.scrollTop;
    this.list.replaceChildren(
      ...rows.map((r) => {
        const c = r.c;
        const row = h('div', {
          class: `hist-row${c.hash === this.selected ? ' selected' : ''}${c.hash === res.head ? ' is-head' : ''}`,
          title: `${c.subject}\n${c.hash.slice(0, 8)} · ${c.author} · ${new Date(c.time * 1000).toLocaleString()}`,
          onclick: () => this.select(c.hash, row),
        },
        graph(r, width, c.hash === res.head),
        h('span', { class: 'hist-text' }, ...c.refs.map(refBadge), h('span', { class: 'hist-subject' }, c.subject)),
        h('span', { class: 'hist-time' }, ago(c.time)));
        return row;
      }),
      ...(res.commits.length >= this.limit
        ? [h('button', { class: 'btn small ghost hist-more', onclick: () => { this.limit += 300; void this.refresh(true); } }, 'Show older commits')]
        : []),
    );
    this.list.scrollTop = scroll;
    if (this.selected && !res.commits.some((c) => c.hash === this.selected)) {
      this.selected = '';
      this.detail.hidden = true;
    }
  }

  private async select(hash: string, row: HTMLElement) {
    this.list.querySelector('.hist-row.selected')?.classList.remove('selected');
    if (this.selected === hash) {
      this.selected = '';
      this.detail.hidden = true;
      return;
    }
    this.selected = hash;
    row.classList.add('selected');
    this.detail.hidden = false;
    this.detail.replaceChildren(h('div', { class: 'empty' }, 'Loading…'));
    let d: Detail;
    try {
      d = await this.rpc.call<Detail>('git.commit', { hash });
    } catch (e) {
      this.detail.replaceChildren(h('div', { class: 'empty' }, String((e as Error).message ?? e)));
      return;
    }
    if (this.selected !== hash) return;
    const [subject, ...body] = d.message.split('\n');
    const copy = h('button', { class: 'hist-hash', title: 'Copy the full commit id', onclick: () => { void navigator.clipboard.writeText(hash); copy.textContent = 'copied'; setTimeout(() => (copy.textContent = hash.slice(0, 8)), 1200); } }, hash.slice(0, 8));
    this.detail.replaceChildren(
      h('div', { class: 'hist-d-subject' }, subject),
      body.join('\n').trim() ? h('div', { class: 'hist-d-body' }, body.join('\n').trim()) : h('span'),
      h('div', { class: 'hist-d-meta' }, copy, ` ${d.author.replace(/\s*<.*>$/, '')} · ${new Date(d.time * 1000).toLocaleString()}`),
      h('div', { class: 'hist-d-files' },
        ...d.files.map((f) =>
          h('div', { class: 'change-row', title: `${f.old ? `${f.old} → ` : ''}${f.path} (${labels[f.status] ?? f.status})`, onclick: () => this.onDiff(f.path, d.parent, hash, f.old) },
            h('span', { class: `status s-${f.status === 'C' ? 'A' : f.status}` }, f.status),
            h('span', { class: 'change-name' }, basename(f.path)),
            h('span', { class: 'change-dir' }, dirname(f.path))))),
      d.files.length ? h('span') : h('div', { class: 'empty' }, 'No file changes (a merge or an empty commit).'),
    );
  }
}

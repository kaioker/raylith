import type { Rpc } from './rpc';
import { dirname, h } from './util';

interface Entry {
  name: string;
  path: string;
  dir: boolean;
}

/** Lazy file tree: folders load when expanded and reload when their contents change. */
export class Tree {
  private expanded = new Map<string, HTMLElement>(); // folder path -> its children container

  constructor(private rpc: Rpc, el: HTMLElement, private onOpen: (path: string) => void) {
    const rootBox = h('div');
    el.append(rootBox);
    this.expanded.set('', rootBox);
    this.renderDir('', rootBox, 0);
  }

  private async renderDir(path: string, box: HTMLElement, depth: number) {
    let entries: Entry[];
    try {
      entries = await this.rpc.call<Entry[]>('fs.list', { path });
    } catch (e) {
      box.replaceChildren(h('div', { class: 'tree-error' }, String(e)));
      return;
    }
    const rows: HTMLElement[] = [];
    for (const e of entries) {
      const pad = { style: `padding-left:${8 + depth * 12}px` };
      if (!e.dir) {
        rows.push(h('div', { class: 'tree-row file', ...pad, title: e.path, onclick: () => this.onOpen(e.path) }, e.name));
        continue;
      }
      const children = h('div');
      const isOpen = this.expanded.has(e.path);
      const caret = h('span', { class: 'caret' }, isOpen ? '▾' : '▸');
      const row = h('div', { class: 'tree-row dir', ...pad, title: e.path }, caret, e.name);
      row.onclick = () => {
        if (this.expanded.has(e.path)) {
          this.collapse(e.path);
          children.replaceChildren();
          caret.textContent = '▸';
        } else {
          this.expanded.set(e.path, children);
          caret.textContent = '▾';
          this.renderDir(e.path, children, depth + 1);
        }
      };
      rows.push(row, children);
      if (isOpen) {
        this.expanded.set(e.path, children);
        this.renderDir(e.path, children, depth + 1);
      }
    }
    box.replaceChildren(...rows);
  }

  private collapse(path: string) {
    for (const p of [...this.expanded.keys()]) {
      if (p === path || p.startsWith(path + '/')) this.expanded.delete(p);
    }
  }

  /** Re-list every expanded folder that contains a changed path. */
  refresh(paths: string[]) {
    const dirs = new Set(paths.map(dirname));
    // a changed path may itself be an expanded folder (deleted/renamed)
    for (const p of paths) if (this.expanded.has(p)) dirs.add(dirname(p));
    for (const d of dirs) {
      const box = this.expanded.get(d);
      if (box) this.renderDir(d, box, d === '' ? 0 : d.split('/').length);
    }
  }
}

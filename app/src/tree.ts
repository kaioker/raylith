import { fileIcon, folderIcon } from './icons';
import type { Rpc } from './rpc';
import { droppedFiles, hasFiles, upload } from './upload';
import { showMenu, type MenuItem } from './menu';
import { basename, dirname, h } from './util';

interface Entry {
  name: string;
  path: string;
  dir: boolean;
}

export interface TreeHooks {
  root: string; // absolute project path on the host, for Copy Path
  /** focus: false when a click opened it, so focus stays in the explorer. */
  open(path: string, focus?: boolean): void | Promise<void>;
  inspect(path: string): void;
  mention(paths: string[]): void;
  /** a file or folder moved or went to the trash, so open tabs can follow */
  moved?(from: string, to: string | null): void;
  error(msg: string): void;
}

/**
 * Lazy file tree: folders load when expanded and reload when their contents
 * change. A click selects (Shift extends the range, Cmd/Ctrl toggles one);
 * double-click or Enter opens. Right-click opens the file menu, Inspect first.
 */
export class Tree {
  private expanded = new Map<string, HTMLElement>(); // folder path -> its children container
  private selected = new Set<string>();
  private anchor: string | null = null; // where a Shift-click range starts

  constructor(private rpc: Rpc, private el: HTMLElement, private hooks: TreeHooks) {
    const rootBox = h('div');
    el.append(rootBox);
    el.tabIndex = 0;
    el.addEventListener('keydown', (e) => this.onKey(e));
    this.dropUploads();
    // right-click on empty space: new file/folder at the top
    el.addEventListener('contextmenu', (e) => {
      if ((e.target as HTMLElement).closest('.tree-row')) return;
      e.preventDefault();
      this.selected.clear();
      this.paint();
      this.showMenu(e, [
        { label: 'New File…', run: () => this.create('', false) },
        { label: 'New Folder…', run: () => this.create('', true) },
        null,
        { label: 'Copy Path', run: () => copy(hooks.root) },
      ]);
    });
    this.expanded.set('', rootBox);
    this.renderDir('', rootBox, 0);
  }

  /** Selected paths, in tree order (folders end with /). */
  selection(): string[] {
    return this.rows()
      .filter((r) => this.selected.has(r.dataset.path!))
      .map((r) => r.dataset.path! + (r.classList.contains('dir') ? '/' : ''));
  }

  hasFocus() {
    return this.el.contains(document.activeElement);
  }

  private rows(): HTMLElement[] {
    return [...this.el.querySelectorAll<HTMLElement>('.tree-row:not(.ghost)')];
  }

  private row(path: string) {
    return this.rows().find((r) => r.dataset.path === path);
  }

  /** Called whenever the selection changes (the composer shares it with Claude). */
  onSelection: () => void = () => {};
  private lastSel = '';

  private paint() {
    for (const r of this.rows()) r.classList.toggle('selected', this.selected.has(r.dataset.path!));
    const now = [...this.selected].sort().join('\0');
    if (now !== this.lastSel) {
      this.lastSel = now;
      this.onSelection();
    }
  }

  /** Updates the selection; true for a plain click. */
  private click(e: MouseEvent, path: string): boolean {
    if (e.shiftKey && this.anchor) {
      const order = this.rows().map((r) => r.dataset.path!);
      let a = order.indexOf(this.anchor);
      let b = order.indexOf(path);
      if (a < 0) a = b;
      if (a > b) [a, b] = [b, a];
      if (!(e.metaKey || e.ctrlKey)) this.selected.clear();
      for (const p of order.slice(a, b + 1)) this.selected.add(p);
    } else if (e.metaKey || e.ctrlKey) {
      this.selected.has(path) ? this.selected.delete(path) : this.selected.add(path);
      this.anchor = path;
    } else {
      this.selected = new Set([path]);
      this.anchor = path;
    }
    this.paint();
    this.el.focus({ preventScroll: true });
    return !(e.shiftKey || e.metaKey || e.ctrlKey);
  }

  private onKey(e: KeyboardEvent) {
    if ((e.target as HTMLElement).tagName === 'INPUT') return;
    const mod = e.metaKey || e.ctrlKey;
    if (e.key === 'Enter') {
      e.preventDefault();
      for (const r of this.rows()) if (r.classList.contains('file') && this.selected.has(r.dataset.path!)) this.hooks.open(r.dataset.path!);
    } else if (e.key === 'F2' && this.selected.size === 1) {
      e.preventDefault();
      this.rename([...this.selected][0]);
    } else if ((e.key === 'Backspace' && mod) || e.key === 'Delete') {
      if (!this.selected.size) return;
      e.preventDefault();
      const paths = this.selection().map((p) => p.replace(/\/$/, ''));
      const n = paths.length;
      // a keyboard delete asks once, in a small menu under the first selected row
      const r = this.row(paths[0])!.getBoundingClientRect();
      this.showMenu({ clientX: r.left + 24, clientY: r.bottom } as MouseEvent, [
        { label: `Move ${n === 1 ? basename(paths[0]) : `${n} items`} to .raylith/trash`, danger: true, run: () => this.trash(paths) },
        { label: 'Cancel', run: () => {} },
      ]);
    } else if (e.key === 'Escape') {
      this.selected.clear();
      this.paint();
    } else if (mod && e.key.toLowerCase() === 'a') {
      e.preventDefault();
      this.selected = new Set(this.rows().map((r) => r.dataset.path!));
      this.paint();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const order = this.rows().map((r) => r.dataset.path!);
      const cur = this.anchor ? order.indexOf(this.anchor) : -1;
      const next = order[Math.max(0, Math.min(order.length - 1, cur + (e.key === 'ArrowDown' ? 1 : -1)))];
      if (!next) return;
      if (e.shiftKey) this.selected.add(next);
      else this.selected = new Set([next]);
      this.anchor = next;
      this.paint();
      this.row(next)?.scrollIntoView({ block: 'nearest' });
    }
  }

  // ---- right-click menu ---------------------------------------------------

  private onContext(e: MouseEvent, entry: Entry) {
    e.preventDefault();
    e.stopPropagation();
    if (!this.selected.has(entry.path)) {
      this.selected = new Set([entry.path]);
      this.anchor = entry.path;
      this.paint();
    }
    this.el.focus({ preventScroll: true });
    const sel = this.rows().filter((r) => this.selected.has(r.dataset.path!));
    const paths = sel.map((r) => r.dataset.path!);
    const files = sel.filter((r) => r.classList.contains('file')).map((r) => r.dataset.path!);
    const mentions = this.selection();
    const n = paths.length;
    const many = n > 1;
    const abs = (p: string) => this.hooks.root.replace(/\/$/, '') + '/' + p;

    const items: (MenuItem | null)[] = [{ label: 'Inspect', run: () => this.hooks.inspect(entry.path) }];
    if (files.length) {
      items.push({ label: files.length > 1 ? `Open ${files.length} Files` : 'Open', keys: '⏎', run: () => files.forEach((f) => this.hooks.open(f)) });
    }
    items.push({ label: many ? `Add ${n} to Claude` : 'Add to Claude', keys: '⌘L', run: () => this.hooks.mention(mentions) });
    if (entry.dir && !many) {
      items.push(null, { label: 'New File…', run: () => this.create(entry.path, false) }, { label: 'New Folder…', run: () => this.create(entry.path, true) });
    }
    items.push(
      null,
      { label: many ? 'Copy Paths' : 'Copy Path', run: () => copy(paths.map(abs).join('\n')) },
      { label: many ? 'Copy Relative Paths' : 'Copy Relative Path', run: () => copy(paths.join('\n')) },
      null,
    );
    if (!many) items.push({ label: 'Rename…', keys: 'F2', run: () => this.rename(entry.path) });
    items.push({
      label: many ? `Delete ${n} Items` : 'Delete',
      keys: '⌘⌫',
      danger: true,
      confirm: `Move ${many ? `${n} items` : basename(entry.path)} to .raylith/trash`,
      run: () => this.trash(paths),
    });
    this.showMenu(e, items);
  }

  private showMenu(e: MouseEvent, items: (MenuItem | null)[]) {
    showMenu(e, items);
  }

  // ---- file operations ----------------------------------------------------

  /** An inline name box in place of a row's label; resolves with the name, or null. */
  private nameBox(host: HTMLElement, initial: string, selectStem: boolean): Promise<string | null> {
    return new Promise((resolve) => {
      const input = h('input', { class: 'tree-input', spellcheck: 'false' });
      input.value = initial;
      host.append(input);
      input.focus();
      const dot = initial.lastIndexOf('.');
      input.setSelectionRange(0, selectStem && dot > 0 ? dot : initial.length);
      let done = false;
      const finish = (v: string | null) => {
        if (done) return;
        done = true;
        input.remove();
        this.el.focus({ preventScroll: true });
        const name = v?.trim() ?? '';
        resolve(name && !name.includes('/') && name !== '.' && name !== '..' ? name : null);
      };
      input.addEventListener('keydown', (e) => {
        e.stopPropagation();
        if (e.key === 'Enter') finish(input.value);
        else if (e.key === 'Escape') finish(null);
      });
      input.addEventListener('blur', () => finish(input.value === initial ? null : input.value));
      for (const ev of ['click', 'dblclick', 'contextmenu']) input.addEventListener(ev, (e) => e.stopPropagation());
    });
  }

  private async rename(path: string) {
    const row = this.row(path);
    if (!row) return;
    const name = basename(path);
    row.classList.add('editing');
    const next = await this.nameBox(row, name, row.classList.contains('file'));
    row.classList.remove('editing');
    if (!next || next === name) return;
    const dir = dirname(path);
    const to = dir ? `${dir}/${next}` : next;
    try {
      await this.rpc.call('fs.rename', { from: path, to });
      this.selected = new Set([to]);
      this.anchor = to;
      this.hooks.moved?.(path, to);
    } catch (e) {
      this.hooks.error(String(e));
    }
  }

  private async create(dir: string, folder: boolean) {
    if (dir && !this.expanded.has(dir)) {
      // open the folder first so the new row shows where the item will go
      this.row(dir)?.click();
      await new Promise((r) => setTimeout(r, 200));
    }
    const target = this.expanded.get(dir);
    if (!target) return;
    const depth = dir === '' ? 0 : dir.split('/').length;
    const ghost = h('div', { class: 'tree-row editing ghost', style: `padding-left:${8 + depth * 12}px` }, folder ? folderIcon(false) : fileIcon(''));
    target.prepend(ghost);
    ghost.scrollIntoView({ block: 'nearest' });
    const name = await this.nameBox(ghost, '', false);
    ghost.remove();
    if (!name) return;
    const path = dir ? `${dir}/${name}` : name;
    try {
      await this.rpc.call(folder ? 'fs.mkdir' : 'fs.create', { path });
      this.selected = new Set([path]);
      this.anchor = path;
      if (!folder) this.hooks.open(path);
    } catch (e) {
      this.hooks.error(String(e));
    }
  }

  private async trash(paths: string[]) {
    try {
      const res = await this.rpc.call<{ moved: string[] }>('fs.trash', { paths });
      for (const p of res.moved) {
        this.selected.delete(p);
        this.hooks.moved?.(p, null);
      }
    } catch (e) {
      this.hooks.error(String(e));
    }
  }

  // ---- rendering ----------------------------------------------------------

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
        const row = h('div', { class: 'tree-row file', ...pad, title: `${e.path}\nEnter to open · double-click to rename` }, fileIcon(e.name), h('span', { class: 'tree-name' }, e.name));
        row.dataset.path = e.path;
        // a click only selects (Enter or right-click > Open opens); double-click renames
        row.addEventListener('click', (ev) => void this.click(ev, e.path));
        row.addEventListener('dblclick', (ev) => {
          if (!(ev.shiftKey || ev.metaKey || ev.ctrlKey)) void this.rename(e.path);
        });
        row.addEventListener('contextmenu', (ev) => this.onContext(ev, e));
        rows.push(row);
        continue;
      }
      const children = h('div');
      const isOpen = this.expanded.has(e.path);
      // no caret: the folder icon shows open or closed
      const icon = h('span', { class: 'icon-slot' }, folderIcon(isOpen));
      const row = h('div', { class: 'tree-row dir', ...pad, title: `${e.path}\nDouble-click to rename` }, icon, h('span', { class: 'tree-name' }, e.name));
      row.dataset.path = e.path;
      const toggle = () => {
        if (this.expanded.has(e.path)) {
          this.collapse(e.path);
          children.replaceChildren();
          icon.replaceChildren(folderIcon(false));
        } else {
          this.expanded.set(e.path, children);
          icon.replaceChildren(folderIcon(true));
          this.renderDir(e.path, children, depth + 1);
        }
      };
      // a plain click selects the folder and opens or closes it; Shift/Cmd only
      // select; double-click renames (and undoes its first click's toggle)
      row.addEventListener('click', (ev) => {
        if (this.click(ev, e.path) && ev.detail < 2) toggle();
      });
      row.addEventListener('dblclick', (ev) => {
        if (ev.shiftKey || ev.metaKey || ev.ctrlKey) return;
        toggle();
        void this.rename(e.path);
      });
      row.addEventListener('contextmenu', (ev) => this.onContext(ev, e));
      rows.push(row, children);
      if (isOpen) {
        this.expanded.set(e.path, children);
        this.renderDir(e.path, children, depth + 1);
      }
    }
    box.replaceChildren(...rows);
    if (this.selected.size) this.paint();
  }

  private collapse(path: string) {
    for (const p of [...this.expanded.keys()]) {
      if (p === path || p.startsWith(path + '/')) this.expanded.delete(p);
    }
  }

  // ---- drop files from your computer to upload them -----------------------

  /** The folder a drop at this point goes into: a folder row, a file's folder, or the top. */
  private dropDir(target: EventTarget | null): string {
    const row = (target as HTMLElement | null)?.closest<HTMLElement>('.tree-row:not(.ghost)');
    if (!row) return '';
    const p = row.dataset.path!;
    return row.classList.contains('dir') ? p : dirname(p);
  }

  private dropUploads() {
    let mark: HTMLElement | null = null;
    const clear = () => {
      mark?.classList.remove('drop-target');
      this.el.classList.remove('drop-root');
      mark = null;
    };
    this.el.addEventListener('dragover', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer!.dropEffect = 'copy';
      const dir = this.dropDir(e.target);
      const row = dir ? this.row(dir) ?? null : null;
      if (row === mark && this.el.classList.contains('drop-root') === !dir) return;
      clear();
      mark = row;
      mark?.classList.add('drop-target');
      this.el.classList.toggle('drop-root', !dir);
      this.el.title = `Drop to upload into ${dir || 'the project folder'}`;
    });
    this.el.addEventListener('dragleave', (e) => {
      if (!this.el.contains(e.relatedTarget as Node | null)) {
        clear();
        this.el.title = '';
      }
    });
    this.el.addEventListener('drop', async (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      const dir = this.dropDir(e.target);
      clear();
      this.el.title = '';
      const { files, tops } = await droppedFiles(e.dataTransfer!);
      const done = await upload(this.rpc, files, dir);
      if (!done?.length) return;
      if (dir && !this.expanded.has(dir)) {
        this.row(dir)?.click(); // show where they went
        await new Promise((r) => setTimeout(r, 200));
      }
      this.refresh(done);
      this.selected = new Set(tops.map((t) => (dir ? `${dir}/${t}` : t)));
      setTimeout(() => {
        this.paint();
        this.row([...this.selected][0])?.scrollIntoView({ block: 'nearest' });
      }, 300);
    });
  }

  /** Re-list every expanded folder that contains a changed path. */
  refresh(paths: string[]) {
    const dirs = new Set(paths.map(dirname));
    // a changed path may itself be an expanded folder (deleted/renamed)
    for (const p of paths) {
      if (this.expanded.has(p)) dirs.add(dirname(p));
    }
    for (const d of dirs) {
      const box = this.expanded.get(d);
      if (box) this.renderDir(d, box, d === '' ? 0 : d.split('/').length);
    }
  }
}

export function copy(text: string) {
  navigator.clipboard.writeText(text).catch(() => {
    const ta = h('textarea', { style: 'position:fixed;opacity:0' });
    ta.value = text;
    document.body.append(ta);
    ta.select();
    document.execCommand('copy');
    ta.remove();
  });
}

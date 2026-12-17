import type { Rpc } from './rpc';
import type { EditorContext, SessionInfo } from './agent';
import { MODELS, MODES } from './agent';
import { basename, debounce, dirname, h } from './util';

// The message box under the Claude pane, with what the VS Code extension
// gives you around it:
//  - the file you're looking at (and your selection) goes along as context;
//    click its chip to stop sharing it
//  - @ completes files and folders in the project, / completes commands
//  - paste or drop images
//  - snippets added with Cmd/Ctrl+L (e.g. selected terminal output)
//  - permission mode and model for the conversation

export interface Outgoing {
  text: string;
  prelude?: string; // context, sent before your text
  context?: string[]; // its labels, shown on your message
  images?: { mediaType: string; data: string }[];
}

interface Opts {
  root: string;
  editorContext: () => EditorContext | null;
  onEditorContext: (cb: () => void) => void;
  treeSelection: () => string[]; // explorer selection, folders end with /
  onTreeSelection: (cb: () => void) => void;
  send: (out: Outgoing) => Promise<boolean>;
  setMode: (mode: string) => void;
  setModel: (model: string) => void;
  /** A command Raylith handles itself (/clear, /resume, ...): true if it did. */
  slash?: (name: string, args: string) => boolean;
}

/** Commands Raylith handles itself, before Claude sees them. */
export const LOCAL_COMMANDS: Record<string, string> = {
  clear: 'Start a new conversation (the others keep running)',
  resume: 'Open a past conversation',
  model: 'Switch model: /model opus, sonnet, haiku or default',
  plan: 'Switch this conversation to plan mode',
  help: 'List the commands',
  login: 'Log in to Claude on this host (in the terminal)',
  doctor: 'Check the Claude Code install (in the terminal)',
};

/** Short descriptions for Claude Code's own commands (anything else is a custom command or skill). */
export const COMMAND_HELP: Record<string, string> = {
  ...LOCAL_COMMANDS,
  compact: 'Summarize the conversation to free up context (/compact focus on …)',
  context: 'Show what fills the context window',
  usage: "Show your plan's usage limits",
  effort: 'Set how hard Claude thinks (low, medium, high, xhigh, max)',
  init: 'Write a CLAUDE.md with notes about this project',
  'code-review': 'Review the current changes for bugs',
  review: 'Review a pull request',
  'security-review': 'Security review of the pending changes',
  simplify: 'Clean up the changed code',
  memory: 'Edit Claude memory files',
  mcp: 'MCP servers',
  agents: 'Subagents',
  config: 'Settings',
  'output-style': 'How Claude writes its answers',
  fast: 'Toggle fast mode',
  recap: 'Summarize this session',
  insights: 'What your sessions spend tokens on',
  rename: 'Rename this conversation',
  'pr-comments': 'Pull request comments',
  'release-notes': "What's new in Claude Code",
  'add-dir': 'Let Claude use another folder',
  goal: 'Set a goal Claude keeps working toward',
  loop: 'Run a prompt on an interval',
  verify: 'Check that a change works',
  debug: 'Debug a problem step by step',
};

interface Snippet {
  label: string;
  text: string;
}

interface MenuItem {
  label: string;
  detail?: string;
  insert: string;
}

const MAX_IMAGE_SIDE = 1568; // larger images are scaled down by the API anyway

export class Composer {
  el: HTMLElement;
  private input: HTMLTextAreaElement;
  private chips: HTMLElement;
  private menuEl: HTMLElement;
  private modeSel: HTMLSelectElement;
  private modelSel: HTMLSelectElement;
  private sendBtn: HTMLButtonElement;
  private snippets: Snippet[] = [];
  private images: { mediaType: string; data: string }[] = [];
  private commands: string[] = [];
  private shareEditor = localStorage.getItem('raylith.shareEditor') !== 'off';
  private shareTree = true; // turned off by clicking the chip, back on when the selection changes
  private menu: { items: MenuItem[]; index: number; start: number } | null = null;
  private findSeq = 0;

  constructor(private rpc: Rpc, private opts: Opts) {
    this.input = h('textarea', {
      class: 'agent-input',
      rows: 3,
      placeholder: 'Ask Claude…  @ for files, / for commands, paste images',
    });
    this.chips = h('div', { class: 'compose-chips' });
    this.menuEl = h('div', { class: 'ac-menu compose-menu', hidden: true });
    this.modeSel = h('select', { class: 'compose-select', title: 'Permission mode: what Claude may do without asking' },
      ...MODES.map(([v, l]) => h('option', { value: v }, l)));
    this.modelSel = h('select', { class: 'compose-select', title: 'Model' }, ...MODELS.map(([v, l]) => h('option', { value: v }, l)));
    this.modeSel.value = localStorage.getItem('raylith.mode') ?? 'default';
    this.modelSel.value = localStorage.getItem('raylith.model') ?? '';
    this.modeSel.onchange = () => {
      localStorage.setItem('raylith.mode', this.modeSel.value);
      this.opts.setMode(this.modeSel.value);
    };
    this.modelSel.onchange = () => {
      localStorage.setItem('raylith.model', this.modelSel.value);
      this.opts.setModel(this.modelSel.value);
    };
    this.sendBtn = h('button', { class: 'btn primary small', onclick: () => this.send() }, 'Send');
    this.el = h('div', { class: 'agent-compose' },
      this.chips,
      h('div', { class: 'compose-box' }, this.menuEl, this.input),
      h('div', { class: 'compose-bar' }, this.modeSel, this.modelSel, h('span', { class: 'spacer' }), h('span', { class: 'compose-hint' }, 'Enter to send'), this.sendBtn));

    this.input.addEventListener('keydown', (e) => this.onKey(e));
    this.input.addEventListener('input', () => this.updateMenu());
    this.input.addEventListener('click', () => this.updateMenu());
    this.input.addEventListener('blur', () => setTimeout(() => this.closeMenu(), 150));
    this.input.addEventListener('paste', (e) => {
      const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
      if (files.length) {
        e.preventDefault();
        files.forEach((f) => this.addImage(f));
      }
    });
    this.el.addEventListener('dragover', (e) => {
      if ([...(e.dataTransfer?.items ?? [])].some((i) => i.type.startsWith('image/'))) e.preventDefault();
    });
    this.el.addEventListener('drop', (e) => {
      const files = [...(e.dataTransfer?.files ?? [])].filter((f) => f.type.startsWith('image/'));
      if (files.length) {
        e.preventDefault();
        files.forEach((f) => this.addImage(f));
      }
    });
    this.opts.onEditorContext(debounce(() => this.renderChips(), 100));
    this.opts.onTreeSelection(() => {
      this.shareTree = true;
      this.renderChips();
    });
    this.renderChips();
  }

  get mode() {
    return this.modeSel.value;
  }
  get model() {
    return this.modelSel.value;
  }

  focus() {
    this.input.focus();
  }

  setText(text: string) {
    this.input.value = text;
    this.input.setSelectionRange(text.length, text.length);
  }

  /** Show the conversation's own mode and model (a new one uses your last choice). */
  setSession(s: SessionInfo | null) {
    const pick = (sel: HTMLSelectElement, value: string, labels: [string, string][]) => {
      if (![...sel.options].some((o) => o.value === value)) sel.append(h('option', { value }, labels.find(([v]) => v === value)?.[1] ?? value));
      sel.value = value;
    };
    if (s) {
      pick(this.modeSel, s.mode || 'default', MODES);
      pick(this.modelSel, s.model || '', MODELS);
    } else {
      this.modeSel.value = localStorage.getItem('raylith.mode') ?? 'default';
      this.modelSel.value = localStorage.getItem('raylith.model') ?? '';
    }
  }

  /** Picks a mode or model as if chosen in the pickers (for /plan and /model). */
  choose(c: { mode?: string; model?: string }) {
    if (c.mode !== undefined) {
      this.modeSel.value = c.mode;
      this.modeSel.onchange?.(new Event('change'));
    }
    if (c.model !== undefined) {
      this.modelSel.value = c.model;
      this.modelSel.onchange?.(new Event('change'));
    }
  }

  focusModel() {
    this.modelSel.focus();
  }

  /** Claude's commands for this host; Raylith's own are always there. */
  setCommands(cmds: string[], terminalOnly: string[] = []) {
    const skip = new Set(terminalOnly.filter((c) => !(c in LOCAL_COMMANDS)));
    const all = new Set([...Object.keys(LOCAL_COMMANDS), ...cmds.map((c) => c.replace(/^\//, ''))]);
    this.commands = [...all].filter((c) => !skip.has(c) && !c.startsWith('__')).sort();
  }

  /** The commands in the / menu, with descriptions where known. */
  commandList(): [string, string][] {
    const rank = (c: string) => (c in COMMAND_HELP ? 0 : c.includes(':') ? 2 : 1);
    return [...this.commands].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b)).map((c) => [c, COMMAND_HELP[c] ?? '']);
  }

  /** Adds @mentions for files (e.g. the tree's selection). */
  mention(paths: string[]) {
    const v = this.input.value;
    const add = paths.map((p) => `@${p}`).join(' ');
    this.input.value = v && !/\s$/.test(v) ? `${v} ${add} ` : `${v}${add} `;
    this.focus();
    this.input.setSelectionRange(this.input.value.length, this.input.value.length);
  }

  addSnippet(label: string, text: string) {
    this.snippets.push({ label, text });
    this.renderChips();
    this.focus();
  }

  // ---- context chips -----------------------------------------------------

  private editorLabel(c: EditorContext) {
    if (!c.selection) return c.path;
    return c.selection.start === c.selection.end ? `${c.path}:${c.selection.start}` : `${c.path}:${c.selection.start}-${c.selection.end}`;
  }

  /** Explorer selection worth sharing: not just the file already open in the editor. */
  private treeFiles(): string[] {
    const sel = this.opts.treeSelection();
    const open = this.opts.editorContext()?.path;
    return sel.length === 1 && sel[0] === open ? [] : sel;
  }

  private treeLabel(sel: string[]) {
    return sel.length === 1 ? sel[0] : `${sel.length} items`;
  }

  private renderChips() {
    const c = this.opts.editorContext();
    const chips: HTMLElement[] = [];
    const sel = this.treeFiles();
    if (sel.length) {
      chips.push(h('button', {
        class: `cchip from-tree${this.shareTree ? '' : ' off'}`,
        title: (this.shareTree ? 'Claude sees what you selected in the explorer. Click to stop sharing it.\n\n' : 'Not shared with Claude. Click to share your explorer selection.\n\n') + sel.join('\n'),
        onclick: () => {
          this.shareTree = !this.shareTree;
          this.renderChips();
        },
      }, h('span', { class: 'cchip-kind' }, 'selected'), this.treeLabel(sel)));
    }
    if (c) {
      chips.push(h('button', {
        class: `cchip from-editor${this.shareEditor ? '' : ' off'}`,
        title: this.shareEditor
          ? `Claude sees ${c.selection ? 'your selection in' : 'that you have open'} ${c.path}. Click to stop sharing it.`
          : 'Not shared with Claude. Click to share the file you have open (and your selection).',
        onclick: () => {
          this.shareEditor = !this.shareEditor;
          localStorage.setItem('raylith.shareEditor', this.shareEditor ? 'on' : 'off');
          this.renderChips();
        },
      }, h('span', { class: 'cchip-kind' }, c.selection ? 'selection' : 'file'), this.editorLabel(c)));
    }
    this.snippets.forEach((s, i) => chips.push(h('span', { class: 'cchip', title: s.text.slice(0, 500) },
      h('span', { class: 'cchip-kind' }, 'snippet'), s.label,
      h('button', { class: 'cchip-x', title: 'Remove', onclick: () => { this.snippets.splice(i, 1); this.renderChips(); } }, '×'))));
    this.images.forEach((im, i) => chips.push(h('span', { class: 'cchip image' },
      h('img', { src: `data:${im.mediaType};base64,${im.data}`, alt: 'image' }),
      h('button', { class: 'cchip-x', title: 'Remove', onclick: () => { this.images.splice(i, 1); this.renderChips(); } }, '×'))));
    this.chips.replaceChildren(...chips);
    this.chips.hidden = !chips.length;
  }

  private async addImage(file: File) {
    try {
      this.images.push(await loadImage(file));
      this.renderChips();
    } catch (e) {
      alert(`Couldn't read that image: ${(e as Error).message}`);
    }
  }

  // ---- sending -----------------------------------------------------------

  private async send() {
    const text = this.input.value.trim();
    if (!text && !this.images.length) return;
    const cmd = /^\/([\w:-]+)(?:\s+([\s\S]*))?$/.exec(text);
    if (cmd && this.opts.slash?.(cmd[1], (cmd[2] ?? '').trim())) {
      this.input.value = '';
      this.closeMenu();
      return;
    }
    const parts: string[] = [];
    const labels: string[] = [];
    const c = this.shareEditor ? this.opts.editorContext() : null;
    if (c) {
      const abs = `${this.opts.root.replace(/\/$/, '')}/${c.path}`;
      if (c.selection && c.selection.text.length <= 20000) {
        parts.push(`<ide_selection>The user selected the lines ${c.selection.start} to ${c.selection.end} from ${abs}:\n${c.selection.text}\n\nThis may or may not be related to the current task.</ide_selection>`);
      } else {
        parts.push(`<ide_opened_file>The user opened the file ${abs} in the IDE. This may or may not be related to the current task.</ide_opened_file>`);
      }
      labels.push(this.editorLabel(c));
    }
    const sel = this.shareTree ? this.treeFiles() : [];
    if (sel.length) {
      const base = this.opts.root.replace(/\/$/, '');
      parts.push(`<ide_selected_files>The user selected these in the file explorer:\n${sel.map((p) => `- ${base}/${p}`).join('\n')}\n\nThis may or may not be related to the current task.</ide_selected_files>`);
      labels.push(this.treeLabel(sel));
    }
    for (const s of this.snippets) {
      parts.push(`<ide_attachment label="${s.label}">\n${s.text}\n</ide_attachment>`);
      labels.push(s.label);
    }
    const out: Outgoing = { text, prelude: parts.join('\n\n') || undefined, context: labels.length ? labels : undefined, images: this.images.length ? this.images : undefined };
    const keep = { value: this.input.value, snippets: this.snippets, images: this.images };
    this.input.value = '';
    this.snippets = [];
    this.images = [];
    this.renderChips();
    this.closeMenu();
    if (!(await this.opts.send(out))) {
      // put it all back so nothing you typed is lost
      this.input.value = keep.value;
      this.snippets = keep.snippets;
      this.images = keep.images;
      this.renderChips();
    }
  }

  // ---- @ and / completion ------------------------------------------------

  private onKey(e: KeyboardEvent) {
    if (this.menu && !this.menuEl.hidden) {
      const n = this.menu.items.length;
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        this.menu.index = (this.menu.index + (e.key === 'ArrowDown' ? 1 : n - 1)) % n;
        this.renderMenu();
        return;
      }
      if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') {
        e.preventDefault();
        this.pick(this.menu.items[this.menu.index]);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        this.closeMenu();
        return;
      }
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      this.send();
    }
  }

  private closeMenu() {
    this.menu = null;
    this.menuEl.hidden = true;
  }

  private updateMenu() {
    const pos = this.input.selectionStart ?? 0;
    const before = this.input.value.slice(0, pos);
    const slash = /^\/([\w:-]*)$/.exec(before);
    if (slash && this.commands.length) {
      const q = slash[1].toLowerCase();
      const items = this.commands
        .filter((c) => c.toLowerCase().includes(q))
        // prefix matches, then the everyday commands, then your own, then plugin skills (ns:name)
        .map((c) => [c, (c.toLowerCase().startsWith(q) ? 0 : 4) + (c in COMMAND_HELP ? 0 : c.includes(':') ? 2 : 1)] as const)
        .sort((a, b) => a[1] - b[1] || a[0].localeCompare(b[0]))
        .map(([c]) => c)
        .slice(0, 40)
        .map((c) => ({ label: `/${c}`, detail: COMMAND_HELP[c], insert: `/${c} ` }));
      return this.showMenu(items, 0);
    }
    const at = /(^|\s)@([^\s@]*)$/.exec(before);
    if (!at) return this.closeMenu();
    const start = pos - at[2].length - 1;
    const seq = ++this.findSeq;
    this.rpc.call<{ path: string; dir: boolean }[]>('fs.find', { query: at[2], limit: 30 }).then((hits) => {
      if (seq !== this.findSeq) return;
      this.showMenu(hits.map((x) => ({
        label: basename(x.path) + (x.dir ? '/' : ''),
        detail: dirname(x.path),
        insert: `@${x.path}${x.dir ? '/' : ''} `,
      })), start);
    }).catch(() => {});
  }

  private showMenu(items: MenuItem[], start: number) {
    if (!items.length) return this.closeMenu();
    this.menu = { items, index: 0, start };
    this.renderMenu();
  }

  private renderMenu() {
    if (!this.menu) return;
    const m = this.menu;
    this.menuEl.replaceChildren(...m.items.map((it, i) => h('div', {
      class: `ac-item${i === m.index ? ' active' : ''}`,
      onmousedown: (e: Event) => {
        e.preventDefault();
        this.pick(it);
      },
    }, h('span', { class: 'ac-label' }, it.label), it.detail ? h('span', { class: 'ac-detail' }, it.detail) : null)));
    this.menuEl.hidden = false;
    this.menuEl.querySelector('.active')?.scrollIntoView({ block: 'nearest' });
  }

  private pick(it: MenuItem) {
    if (!this.menu) return;
    const pos = this.input.selectionStart ?? 0;
    const v = this.input.value;
    const start = it.insert.startsWith('/') ? 0 : this.menu.start;
    this.input.value = v.slice(0, start) + it.insert + v.slice(pos);
    const caret = start + it.insert.length;
    this.input.setSelectionRange(caret, caret);
    this.closeMenu();
    if (it.insert.endsWith('/ ')) {
      // a folder: keep completing inside it
      this.input.value = this.input.value.slice(0, caret - 1) + this.input.value.slice(caret);
      this.input.setSelectionRange(caret - 1, caret - 1);
      this.updateMenu();
    }
    this.input.focus();
  }
}

/** Reads an image file as base64, scaled down if it is very large. */
async function loadImage(file: File): Promise<{ mediaType: string; data: string }> {
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const scale = Math.min(1, MAX_IMAGE_SIDE / Math.max(img.naturalWidth, img.naturalHeight));
    const keep = scale === 1 && file.size < 3.5e6 && /^image\/(png|jpeg|gif|webp)$/.test(file.type);
    if (keep) {
      const buf = new Uint8Array(await file.arrayBuffer());
      let bin = '';
      for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000));
      return { mediaType: file.type, data: btoa(bin) };
    }
    const canvas = document.createElement('canvas');
    canvas.width = Math.round(img.naturalWidth * scale);
    canvas.height = Math.round(img.naturalHeight * scale);
    canvas.getContext('2d')!.drawImage(img, 0, 0, canvas.width, canvas.height);
    const type = file.type === 'image/png' ? 'image/png' : 'image/jpeg';
    const dataUrl = canvas.toDataURL(type, 0.9);
    return { mediaType: type, data: dataUrl.slice(dataUrl.indexOf(',') + 1) };
  } finally {
    URL.revokeObjectURL(url);
  }
}

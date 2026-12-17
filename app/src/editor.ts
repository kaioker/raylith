import * as monaco from 'monaco-editor';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import JsonWorker from 'monaco-editor/language/json/json.worker?worker';
import CssWorker from 'monaco-editor/language/css/css.worker?worker';
import HtmlWorker from 'monaco-editor/language/html/html.worker?worker';
import TsWorker from 'monaco-editor/language/typescript/ts.worker?worker';
import type { Rpc } from './rpc';
import type { EditorContext, Review } from './agent';
import { showMenu } from './menu';
import { looksLikeSshConfig, registerSshConfig, SSH_CONFIG } from './sshconfig';
import { basename, h } from './util';

self.MonacoEnvironment = {
  getWorker(_id: string, label: string) {
    switch (label) {
      case 'json':
        return new JsonWorker();
      case 'css':
      case 'scss':
      case 'less':
        return new CssWorker();
      case 'html':
      case 'handlebars':
      case 'razor':
        return new HtmlWorker();
      case 'typescript':
      case 'javascript':
        return new TsWorker();
      default:
        return new EditorWorker();
    }
  },
};

// Monaco's TS service only sees open files, so cross-file errors would be
// noise. Keep syntax checks; Claude is the "language server" here.
for (const d of [monaco.typescript.typescriptDefaults, monaco.typescript.javascriptDefaults]) {
  d.setDiagnosticsOptions({ noSemanticValidation: true, noSyntaxValidation: false });
}

registerSshConfig();
monaco.editor.defineTheme('azule', {
  base: 'vs',
  inherit: true,
  rules: [
    { token: 'comment', foreground: '696969', fontStyle: 'italic' },
    { token: 'keyword', foreground: '00706c' },
    { token: 'string', foreground: '8a4b00' },
    { token: 'number', foreground: '9a2a1f' },
    { token: 'type', foreground: '005f8a' },
    // ssh config (sshconfig.ts)
    { token: 'keyword.block', foreground: '00706c', fontStyle: 'bold' },
    { token: 'host.pattern', foreground: '005f8a', fontStyle: 'bold' },
    { token: 'host.wildcard', foreground: 'b06d00', fontStyle: 'bold' },
    { token: 'attribute', foreground: '2f5d9b' },
    { token: 'constant', foreground: '7a3e9d' },
    { token: 'variable', foreground: 'b06d00' },
    { token: 'operator', foreground: 'c22a1f' },
    { token: 'invalid', foreground: 'c22a1f', fontStyle: 'underline' },
  ],
  colors: {
    'editor.background': '#e4e8eb',
    'editor.foreground': '#272727',
    'editorGutter.background': '#e4e8eb',
    'editorLineNumber.foreground': '#8a9296',
    'editorLineNumber.activeForeground': '#272727',
    'editor.lineHighlightBackground': '#00000008',
    'editor.lineHighlightBorder': '#00000000',
    'editor.selectionBackground': '#00878240',
    'editor.inactiveSelectionBackground': '#00878222',
    'editorCursor.foreground': '#008782',
    'editorIndentGuide.background1': '#a1acb066',
    'editorWidget.background': '#e4e8eb',
    'editorWidget.border': '#696969',
    'editorSuggestWidget.selectedBackground': '#00878233',
    'focusBorder': '#008782',
    'scrollbarSlider.background': '#69696940',
    'scrollbarSlider.hoverBackground': '#69696970',
    'diffEditor.insertedTextBackground': '#00878230',
    'diffEditor.insertedLineBackground': '#0087821a',
    'diffEditor.removedTextBackground': '#c22a1f30',
    'diffEditor.removedLineBackground': '#c22a1f14',
  },
});

const editorOptions: monaco.editor.IStandaloneEditorConstructionOptions = {
  theme: 'azule',
  automaticLayout: true,
  fontSize: 13,
  minimap: { enabled: false },
  scrollBeyondLastLine: false,
  renderWhitespace: 'selection',
  tabSize: 2,
};

function languageFor(path: string): string {
  const name = basename(path).toLowerCase();
  for (const lang of monaco.languages.getLanguages()) {
    if (lang.filenames?.some((f) => f.toLowerCase() === name)) return lang.id;
    if (lang.extensions?.some((ext) => name.endsWith(ext.toLowerCase()))) return lang.id;
  }
  return 'plaintext';
}

interface OpenFile {
  path: string;
  model: monaco.editor.ITextModel;
  savedVersion: number;
  conflict: boolean; // changed on disk while we had unsaved edits
  tab: HTMLElement;
  view: monaco.editor.ICodeEditorViewState | null;
  untitled?: string; // a new buffer not saved anywhere yet: its tab name ("Untitled-1")
}

/** The tab name of a file. */
function tabName(f: OpenFile) {
  return f.untitled ?? basename(f.path);
}

type Mode = 'edit' | 'diff' | 'claude';

/**
 * The tabbed editor area. The first tab is always Claude (the conversation),
 * and it is the one shown by default; files open in tabs after it.
 */
export class Editors {
  private files = new Map<string, OpenFile>();
  private active: string | null = null; // the file tab shown, null when Claude (or a review) is
  private lastFile: string | null = null; // the file you last looked at: Claude's editor context
  private editor: monaco.editor.IStandaloneCodeEditor;
  private diff: monaco.editor.IStandaloneDiffEditor;
  private diffOriginal: monaco.editor.ITextModel | null = null;
  private diffPast: monaco.editor.ITextModel | null = null; // a commit's side, in History diffs
  private claudeTab: HTMLElement;
  private claudeDot: HTMLElement;
  private contextListeners: (() => void)[] = [];
  private untitledCount = 0;
  onShowClaude: () => void = () => {};
  onNewClaude: () => void = () => {};

  // edit proposals from Claude waiting for your decision (newest shown first)
  private reviews = new Map<string, Review>();
  private reviewing: { id: string; original: monaco.editor.ITextModel; modified: monaco.editor.ITextModel } | null = null;
  private reviewBar: HTMLElement;

  constructor(
    private rpc: Rpc,
    private tabsEl: HTMLElement,
    private editorEl: HTMLElement,
    private diffEl: HTMLElement,
    private claudeEl: HTMLElement,
  ) {
    this.editor = monaco.editor.create(editorEl, { ...editorOptions, model: null });
    this.diff = monaco.editor.createDiffEditor(diffEl, {
      ...editorOptions,
      renderSideBySide: true,
      originalEditable: false,
      renderMarginRevertIcon: true, // the arrows between the sides undo one change
    });
    this.editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => this.save());
    this.diff.getModifiedEditor().addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => this.save());
    this.editor.onDidChangeCursorSelection(() => this.contextChanged());
    this.claudeDot = h('span', { class: 'sdot' });
    this.claudeTab = h('div', { class: 'tab claude-tab', title: 'Claude (Cmd/Ctrl+L)', onclick: () => this.showClaude() }, this.claudeDot, h('span', { class: 'tab-name' }, 'Claude'));
    tabsEl.append(this.claudeTab);
    // double-click the empty part of the tab bar for a new Claude conversation;
    // right-click anywhere on it for New Claude / New Document
    tabsEl.addEventListener('dblclick', (e) => {
      if (e.target === tabsEl) this.newClaude();
    });
    tabsEl.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      showMenu(e, [
        { label: 'New Claude', run: () => this.newClaude() },
        { label: 'New Document', run: () => this.newFile() },
      ]);
    });
    this.reviewBar = h('div', { class: 'review-bar', hidden: true });
    diffEl.parentElement!.prepend(this.reviewBar);
    this.showMode('claude');
  }

  private showMode(mode: Mode) {
    this.editorEl.hidden = mode !== 'edit';
    this.diffEl.hidden = mode !== 'diff';
    this.claudeEl.hidden = mode !== 'claude';
    if (mode !== 'diff' || !this.reviewing) this.reviewBar.hidden = true;
    this.claudeTab.classList.toggle('active', mode === 'claude');
  }

  /** A fresh conversation in the Claude tab (the others keep running). */
  newClaude() {
    this.showClaude();
    this.onNewClaude();
  }

  showClaude() {
    this.leaveReview();
    this.setActive(null);
    this.showMode('claude');
    this.onShowClaude();
  }

  /** Claude's state on its tab: working, or waiting for you. */
  setClaudeState(state: 'busy' | 'waiting' | 'idle') {
    this.claudeDot.className = `sdot ${state}`;
  }

  // ---- Claude's view of the editor ----------------------------------------

  onContext(cb: () => void) {
    this.contextListeners.push(cb);
  }

  private contextChanged() {
    for (const cb of this.contextListeners) cb();
  }

  /** The file you last looked at, and your selection in it. */
  context(): EditorContext | null {
    const f = this.lastFile ? this.files.get(this.lastFile) : undefined;
    if (!f || f.untitled) return null;
    let selection: EditorContext['selection'] = null;
    const sel = this.editor.getModel() === f.model ? this.editor.getSelection() : null;
    if (sel && !sel.isEmpty()) {
      const end = sel.endColumn === 1 && sel.endLineNumber > sel.startLineNumber ? sel.endLineNumber - 1 : sel.endLineNumber;
      selection = { start: sel.startLineNumber, end, text: f.model.getValueInRange(sel) };
    }
    return { path: f.path, selection };
  }

  // ---- reviewing Claude's proposed edits ----------------------------------

  review(r: Review) {
    this.reviews.set(r.id, r);
    this.showReview(r);
  }

  closeReview(id: string) {
    if (!this.reviews.delete(id)) return;
    if (this.reviewing?.id !== id) return;
    this.leaveReview();
    const next = [...this.reviews.values()].pop();
    if (next) this.showReview(next);
    else this.showClaude(); // back to the conversation
  }

  private leaveReview() {
    if (!this.reviewing) return;
    if (this.diff.getModel()?.modified === this.reviewing.modified) this.diff.setModel(null);
    this.reviewing.original.dispose();
    this.reviewing.modified.dispose();
    this.reviewing = null;
    this.reviewBar.hidden = true;
  }

  private showReview(r: Review) {
    this.leaveReview();
    this.setActive(null);
    const lang = languageFor(r.path);
    const original = monaco.editor.createModel(r.original, lang);
    const modified = monaco.editor.createModel(r.proposed, lang);
    this.reviewing = { id: r.id, original, modified };
    this.diff.setModel({ original, modified });
    const accept = h('button', { class: 'btn primary small', onclick: () => { accept.disabled = reject.disabled = true; r.onAccept(modified.getValue()); } }, 'Accept');
    const reject = h('button', { class: 'btn small', onclick: () => { accept.disabled = reject.disabled = true; r.onReject(); } }, 'Reject');
    const more = this.reviews.size - 1;
    this.reviewBar.replaceChildren(
      h('span', { class: 'review-title' }, `Claude wants to ${r.original === '' ? 'create' : 'change'} `, h('b', {}, r.path)),
      h('span', { class: 'review-hint' }, 'Edit the right side or use the arrows to undo parts, then accept.'),
      more > 0 ? h('span', { class: 'review-more' }, `+${more} more`) : '',
      h('span', { class: 'spacer' }),
      accept,
      reject,
    );
    this.showMode('diff');
    this.reviewBar.hidden = false;
  }

  private async load(path: string): Promise<OpenFile | null> {
    const existing = this.files.get(path);
    if (existing) return existing;
    const res = await this.rpc.call<{ content?: string; binary?: boolean; tooLarge?: boolean; size: number }>(
      'fs.read',
      { path },
    );
    if (res.content === undefined) {
      alert(`${path} is ${res.binary ? 'a binary file' : 'too large'} (${res.size} bytes) and can't be edited here.`);
      return null;
    }
    let lang = languageFor(path);
    // Monaco calls any file named `config` ini; an ssh config wins when it reads like one
    if ((lang === 'plaintext' || lang === 'ini') && looksLikeSshConfig(path, res.content)) lang = SSH_CONFIG;
    const model = monaco.editor.createModel(res.content, lang, monaco.Uri.from({ scheme: 'file', path: '/' + path }));
    return this.addTab(path, model);
  }

  private addTab(path: string, model: monaco.editor.ITextModel, untitled?: string): OpenFile {
    const file: OpenFile = {
      path,
      model,
      savedVersion: model.getAlternativeVersionId(),
      conflict: false,
      view: null,
      untitled,
      tab: h('div', { class: 'tab', onclick: () => this.open(file.path) }),
    };
    file.tab.append(
      h('span', { class: 'tab-name' }),
      h('span', {
        class: 'tab-close',
        title: 'Close',
        onclick: (e: Event) => {
          e.stopPropagation();
          this.closeFromX(file);
        },
      }, '×'),
    );
    // right-click a tab to close it (or the others)
    file.tab.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      e.stopPropagation(); // not the tab bar's New Claude / New Document menu
      const others = [...this.files.keys()].filter((p) => p !== file.path);
      showMenu(e, [
        { label: 'Close', run: () => this.close(file.path) },
        others.length ? { label: 'Close Others', run: () => others.forEach((p) => this.close(p)) } : null,
        others.length ? { label: 'Close All', run: () => [...others, file.path].forEach((p) => this.close(p)) } : null,
      ]);
    });
    this.nameTab(file);
    model.onDidChangeContent(() => this.updateTab(file));
    this.files.set(path, file);
    this.tabsEl.append(file.tab);
    return file;
  }

  private nameTab(f: OpenFile) {
    f.tab.querySelector('.tab-name')!.textContent = tabName(f);
    f.tab.title = f.untitled ? `${f.untitled} (not saved yet; Cmd/Ctrl+S to pick a name)` : f.path;
  }

  /** A new, empty, unsaved file in its own tab. */
  newFile() {
    const name = `Untitled-${++this.untitledCount}`;
    const key = `untitled:${this.untitledCount}`; // never a project path: those have no ':' prefix like this
    this.addTab(key, monaco.editor.createModel('', 'plaintext'), name);
    this.open(key);
  }

  private isDirty(f: OpenFile) {
    if (f.untitled) return f.model.getValueLength() > 0; // an empty new file closes without asking
    return f.model.getAlternativeVersionId() !== f.savedVersion;
  }

  private updateTab(f: OpenFile) {
    f.tab.classList.toggle('dirty', this.isDirty(f));
    f.tab.classList.toggle('conflict', f.conflict);
    f.tab.classList.toggle('active', f.path === this.active);
  }

  private setActive(path: string | null) {
    if (this.active && this.active !== path) {
      const prev = this.files.get(this.active);
      if (prev && !this.editorEl.hidden) prev.view = this.editor.saveViewState();
    }
    this.active = path;
    if (path) this.lastFile = path;
    for (const f of this.files.values()) this.updateTab(f);
    this.contextChanged();
  }

  /** `focus: false` leaves keyboard focus where it is (opened from an explorer click). */
  async open(path: string, line?: number, focus = true) {
    const f = await this.load(path);
    if (!f) return;
    this.leaveReview();
    this.setActive(path);
    this.showMode('edit');
    if (this.editor.getModel() !== f.model) {
      this.editor.setModel(f.model);
      if (f.view) this.editor.restoreViewState(f.view);
    }
    if (line) {
      this.editor.revealLineInCenter(line);
      this.editor.setPosition({ lineNumber: line, column: 1 });
    }
    if (focus) this.editor.focus();
  }

  /** Side-by-side diff of HEAD vs the working file (edits on the right are real edits). */
  async showDiff(path: string) {
    this.leaveReview();
    const orig = await this.rpc.call<{ exists: boolean; content: string }>('git.original', { path });
    let modified: monaco.editor.ITextModel;
    const exists = await this.rpc.call('fs.read', { path }).then(() => true, () => false);
    if (exists) {
      const f = await this.load(path);
      if (!f) return;
      modified = f.model;
      this.setActive(path);
    } else {
      modified = monaco.editor.createModel('', languageFor(path)); // deleted file
      this.setActive(null);
    }
    this.diffOriginal?.dispose();
    this.diffOriginal = monaco.editor.createModel(orig.content, languageFor(path));
    this.diff.updateOptions({ readOnly: false });
    this.diff.setModel({ original: this.diffOriginal, modified });
    this.diffPast?.dispose();
    this.diffPast = null;
    this.showMode('diff');
  }

  /** What one commit did to a file (read-only): its parent's version vs its own. Paths are from the repository's top. */
  async showCommitDiff(path: string, parent: string, hash: string, oldPath = '') {
    this.leaveReview();
    const at = (rev: string, p: string) =>
      rev ? this.rpc.call<{ exists: boolean; content: string }>('git.fileAt', { rev, path: p }) : Promise.resolve({ exists: false, content: '' });
    const [before, after] = await Promise.all([at(parent, oldPath || path), at(hash, path)]);
    this.setActive(null);
    const old = [this.diffOriginal, this.diffPast];
    this.diffOriginal = monaco.editor.createModel(before.content, languageFor(oldPath || path));
    this.diffPast = monaco.editor.createModel(after.content, languageFor(path));
    this.diff.updateOptions({ readOnly: true });
    this.diff.setModel({ original: this.diffOriginal, modified: this.diffPast });
    old.forEach((m) => m?.dispose());
    this.showMode('diff');
  }

  async save(path = this.active) {
    if (!path) return;
    const f = this.files.get(path);
    if (!f) return;
    if (f.untitled) return this.saveAs(f);
    if (f.conflict && !confirm(`${path} changed on disk since you opened it. Overwrite it with your version?`)) return;
    const version = f.model.getAlternativeVersionId();
    await this.rpc.call('fs.write', { path, content: f.model.getValue() });
    f.savedVersion = version;
    f.conflict = false;
    this.updateTab(f);
  }

  /** First save of a new file: ask for its path in the tab, then write it there. */
  private async saveAs(f: OpenFile) {
    const name = f.tab.querySelector<HTMLElement>('.tab-name')!;
    const input = h('input', { class: 'tree-input tab-input', spellcheck: 'false', placeholder: 'path/in/project.ext' });
    const dir = this.lastFile && !this.files.get(this.lastFile)?.untitled && this.lastFile.includes('/') ? this.lastFile.slice(0, this.lastFile.lastIndexOf('/') + 1) : '';
    input.value = dir;
    name.hidden = true;
    name.after(input);
    input.focus();
    const to = await new Promise<string | null>((resolve) => {
      let done = false;
      const finish = (v: string | null) => {
        if (done) return;
        done = true;
        input.remove();
        name.hidden = false;
        resolve(v?.trim().replace(/^\.?\/+/, '') || null);
      };
      input.addEventListener('keydown', (e) => {
        e.stopPropagation();
        if (e.key === 'Enter') finish(input.value);
        else if (e.key === 'Escape') finish(null);
      });
      input.addEventListener('blur', () => finish(null));
      for (const ev of ['click', 'dblclick', 'mousedown']) input.addEventListener(ev, (e) => e.stopPropagation());
    });
    if (!to || to.endsWith('/')) {
      if (to) alert('Give the file a name, not just a folder.');
      return this.editor.focus();
    }
    if (this.files.has(to)) return alert(`${to} is already open in a tab.`);
    const exists = await this.rpc.call('fs.stat', { path: to }).then(() => true, () => false);
    if (exists && !confirm(`${to} already exists. Replace it?`)) return;
    try {
      await this.rpc.call('fs.write', { path: to, content: f.model.getValue() });
    } catch (e) {
      return alert(String(e));
    }
    // the tab becomes that file's tab, keeping its undo history
    this.files.delete(f.path);
    const was = f.path;
    f.path = to;
    f.untitled = undefined;
    f.savedVersion = f.model.getAlternativeVersionId();
    this.files.set(to, f);
    monaco.editor.setModelLanguage(f.model, languageFor(to));
    if (this.active === was) this.active = to;
    if (this.lastFile === was) this.lastFile = to;
    this.nameTab(f);
    this.updateTab(f);
    this.contextChanged();
    this.editor.focus();
  }

  /**
   * Closing with the × works like Chrome: until the pointer leaves the tab bar,
   * tabs keep their places and the ones after the closed tab take its width,
   * so the next tab's × slides in under the pointer and you can keep clicking.
   */
  private closeFromX(f: OpenFile) {
    const tabs = [...this.tabsEl.querySelectorAll<HTMLElement>('.tab')];
    const i = tabs.indexOf(f.tab);
    const w = f.tab.getBoundingClientRect().width;
    if (!this.tabsEl.classList.contains('closing')) {
      tabs.forEach((t) => (t.style.width = `${t.getBoundingClientRect().width}px`)); // freeze where they are
      this.tabsEl.classList.add('closing');
      const release = () => {
        this.tabsEl.classList.remove('closing');
        this.tabsEl.querySelectorAll<HTMLElement>('.tab').forEach((t) => (t.style.width = ''));
      };
      this.tabsEl.addEventListener('mouseleave', release, { once: true });
    }
    tabs.slice(i + 1).forEach((t) => {
      if (!t.classList.contains('claude-tab')) t.style.width = `${w}px`;
    });
    this.close(f.path);
  }

  close(path: string) {
    const f = this.files.get(path);
    if (!f) return;
    if (this.isDirty(f) && !confirm(`${tabName(f)} has unsaved changes. Close anyway?`)) return;
    f.tab.remove();
    if (this.editor.getModel() === f.model) this.editor.setModel(null);
    if (this.diff.getModel()?.modified === f.model) this.diff.setModel(null);
    f.model.dispose();
    this.files.delete(path);
    if (this.lastFile === path) this.lastFile = null;
    if (this.active === path) {
      const next = [...this.files.keys()].pop();
      if (next) this.open(next);
      else this.showClaude();
    }
    this.contextChanged();
  }

  /** A file or folder was renamed (to) or moved to the trash (null) from the explorer. */
  moved(from: string, to: string | null) {
    for (const [path, f] of [...this.files]) {
      if (f.untitled) continue;
      if (path !== from && !path.startsWith(from + '/')) continue;
      if (this.isDirty(f)) continue; // keep unsaved work open under its old name
      const wasActive = this.active === path;
      this.close(path);
      if (to && wasActive) this.open(to + path.slice(from.length));
    }
  }

  /** Called on fs.changed: reload clean files in place, flag dirty ones. */
  async onDiskChange(paths: string[]) {
    for (const path of paths) {
      const f = this.files.get(path);
      if (!f || f.untitled) continue;
      let content: string | undefined;
      try {
        content = (await this.rpc.call<{ content?: string }>('fs.read', { path })).content;
      } catch {
        continue; // deleted; keep the buffer so nothing is lost
      }
      if (content === undefined || content === f.model.getValue()) continue;
      if (this.isDirty(f)) {
        f.conflict = true;
      } else {
        // pushEditOperations keeps undo history, unlike setValue
        f.model.pushEditOperations([], [{ range: f.model.getFullModelRange(), text: content }], () => null);
        f.savedVersion = f.model.getAlternativeVersionId();
      }
      this.updateTab(f);
    }
  }

  hasUnsaved() {
    return [...this.files.values()].some((f) => this.isDirty(f));
  }
}

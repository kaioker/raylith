import * as monaco from 'monaco-editor';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import JsonWorker from 'monaco-editor/language/json/json.worker?worker';
import CssWorker from 'monaco-editor/language/css/css.worker?worker';
import HtmlWorker from 'monaco-editor/language/html/html.worker?worker';
import TsWorker from 'monaco-editor/language/typescript/ts.worker?worker';
import type { Rpc } from './rpc';
import type { EditorContext, Review } from './agent';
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

monaco.editor.defineTheme('azule', {
  base: 'vs',
  inherit: true,
  rules: [
    { token: 'comment', foreground: '696969', fontStyle: 'italic' },
    { token: 'keyword', foreground: '00706c' },
    { token: 'string', foreground: '8a4b00' },
    { token: 'number', foreground: '9a2a1f' },
    { token: 'type', foreground: '005f8a' },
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
  private claudeTab: HTMLElement;
  private claudeDot: HTMLElement;
  private contextListeners: (() => void)[] = [];
  onShowClaude: () => void = () => {};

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
    if (!f) return null;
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
    const model = monaco.editor.createModel(res.content, languageFor(path), monaco.Uri.from({ scheme: 'file', path: '/' + path }));
    const file: OpenFile = {
      path,
      model,
      savedVersion: model.getAlternativeVersionId(),
      conflict: false,
      view: null,
      tab: h(
        'div',
        { class: 'tab', title: path, onclick: () => this.open(path) },
        h('span', { class: 'tab-name' }, basename(path)),
        h('span', {
          class: 'tab-close',
          title: 'Close',
          onclick: (e: Event) => {
            e.stopPropagation();
            this.close(path);
          },
        }, '×'),
      ),
    };
    model.onDidChangeContent(() => this.updateTab(file));
    this.files.set(path, file);
    this.tabsEl.append(file.tab);
    return file;
  }

  private isDirty(f: OpenFile) {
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

  async open(path: string, line?: number) {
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
    this.editor.focus();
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
    this.diff.setModel({ original: this.diffOriginal, modified });
    this.showMode('diff');
  }

  async save(path = this.active) {
    if (!path) return;
    const f = this.files.get(path);
    if (!f) return;
    if (f.conflict && !confirm(`${path} changed on disk since you opened it. Overwrite it with your version?`)) return;
    const version = f.model.getAlternativeVersionId();
    await this.rpc.call('fs.write', { path, content: f.model.getValue() });
    f.savedVersion = version;
    f.conflict = false;
    this.updateTab(f);
  }

  close(path: string) {
    const f = this.files.get(path);
    if (!f) return;
    if (this.isDirty(f) && !confirm(`${basename(path)} has unsaved changes. Close anyway?`)) return;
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
      if (!f) continue;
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

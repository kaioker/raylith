import * as monaco from 'monaco-editor';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import JsonWorker from 'monaco-editor/language/json/json.worker?worker';
import CssWorker from 'monaco-editor/language/css/css.worker?worker';
import HtmlWorker from 'monaco-editor/language/html/html.worker?worker';
import TsWorker from 'monaco-editor/language/typescript/ts.worker?worker';
import type { Rpc } from './rpc';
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

export class Editors {
  private files = new Map<string, OpenFile>();
  private active: string | null = null;
  private editor: monaco.editor.IStandaloneCodeEditor;
  private diff: monaco.editor.IStandaloneDiffEditor;
  private diffOriginal: monaco.editor.ITextModel | null = null;
  private placeholder: HTMLElement;

  constructor(
    private rpc: Rpc,
    private tabsEl: HTMLElement,
    private editorEl: HTMLElement,
    private diffEl: HTMLElement,
  ) {
    this.editor = monaco.editor.create(editorEl, { ...editorOptions, model: null });
    this.diff = monaco.editor.createDiffEditor(diffEl, {
      ...editorOptions,
      renderSideBySide: true,
      originalEditable: false,
    });
    this.editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => this.save());
    this.diff.getModifiedEditor().addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => this.save());
    this.placeholder = h('div', { class: 'placeholder' }, 'Open a file from the tree, or ask Claude.');
    editorEl.parentElement!.append(this.placeholder);
    this.showMode('none');
  }

  private showMode(mode: 'edit' | 'diff' | 'none') {
    this.editorEl.hidden = mode !== 'edit';
    this.diffEl.hidden = mode !== 'diff';
    this.placeholder.hidden = mode !== 'none';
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
    for (const f of this.files.values()) this.updateTab(f);
  }

  async open(path: string, line?: number) {
    const f = await this.load(path);
    if (!f) return;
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
    if (this.active === path) {
      const next = [...this.files.keys()].pop();
      if (next) this.open(next);
      else {
        this.setActive(null);
        this.showMode('none');
      }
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

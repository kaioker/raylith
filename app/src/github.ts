import type { Rpc } from './rpc';
import { h } from './util';
import { openUrl } from './windows';

interface GhState {
  repo: boolean;
  top?: string;
  hasCommits: boolean;
  remote?: string;
  slug?: string;
  url?: string;
  name: string;
  gh: { installed: boolean; loggedIn: boolean; user?: string; installCmd?: string; loginCmd?: string };
}

interface Preview {
  files: number;
  bytes: number;
  warnings: { path: string; why: string; size?: number; block?: boolean }[];
}

export interface GitHubHooks {
  hostName: string;
  runInTerminal: (cmd: string) => Promise<void>;
  published: () => void; // the repository changed: refresh Changes, History, status bar
}

const GH_ICON =
  '<svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z"/></svg>';

const ghIcon = () => {
  const s = h('span', { class: 'gh-icon' });
  s.innerHTML = GH_ICON;
  return s;
};

const mb = (n: number) => (n >= 1 << 20 ? `${(n / (1 << 20)).toFixed(n >= 10 << 20 ? 0 : 1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

/**
 * The top of the Changes tab: a link to the project on GitHub, or, for a
 * folder that isn't there yet, Publish to GitHub: git init, a first commit
 * (after a look at what it would upload) and a new GitHub repository, pushed.
 * It drives the GitHub CLI (gh) on the host, so your GitHub login stays there.
 */
export class GitHubCard {
  el = h('div', { class: 'gh-card', hidden: true });
  private state: GhState | null = null;
  private open = false; // the publish form is showing
  private busy = false;
  private error = '';
  private poll = 0;
  private preview: Preview | null = null;
  private exclude = new Set<string>();
  private name = '';
  private priv = true;
  private desc = '';

  constructor(private rpc: Rpc, private hooks: GitHubHooks) {
    void this.refresh();
  }

  async refresh() {
    try {
      this.state = await this.rpc.call<GhState>('git.github');
    } catch {
      this.state = null; // an older raylithd
    }
    this.render();
    return this.state;
  }

  private watch(done: (s: GhState) => boolean) {
    clearInterval(this.poll);
    const started = Date.now();
    this.poll = window.setInterval(async () => {
      const s = await this.refresh();
      if ((s && done(s)) || Date.now() - started > 10 * 60_000) clearInterval(this.poll);
    }, 3000);
  }

  private async inTerminal(cmd: string, done: (s: GhState) => boolean) {
    this.error = '';
    try {
      await this.hooks.runInTerminal(cmd);
      this.watch(done);
    } catch (e) {
      this.error = `The terminal didn't start: ${(e as Error).message ?? e}`;
    }
    this.render();
  }

  private async startPublish() {
    this.open = true;
    this.error = '';
    this.name ||= this.state?.name ?? '';
    this.render();
    if (this.state && !this.state.hasCommits) {
      this.preview = null;
      try {
        this.preview = await this.rpc.call<Preview>('git.preview');
        this.exclude = new Set(this.preview.warnings.map((w) => w.path)); // all left out unless you tick them back in
      } catch (e) {
        this.error = String((e as Error).message ?? e);
      }
      this.render();
    }
  }

  private async publish() {
    if (this.busy) return;
    this.busy = true;
    this.error = '';
    this.render();
    try {
      this.state = await this.rpc.call<GhState>('git.publish', { name: this.name.trim(), private: this.priv, description: this.desc, exclude: [...this.exclude] });
      this.open = false;
      this.hooks.published();
    } catch (e) {
      this.error = String((e as Error).message ?? e);
    }
    this.busy = false;
    this.render();
  }

  private set(...nodes: (Node | null)[]) {
    this.el.replaceChildren(...nodes.filter((n): n is Node => !!n));
  }

  private render() {
    const s = this.state;
    // nothing to offer inside a bigger repository or one with another remote
    this.el.hidden = !s || !!s.top || (!!s.remote && !s.slug);
    if (this.el.hidden || !s) return;
    if (s.slug) {
      this.el.className = 'gh-card gh-linked';
      this.set(
        h('button', { class: 'gh-link', title: `Open ${s.url} in your browser`, onclick: () => void openUrl(s.url!) }, ghIcon(), h('span', {}, s.slug), h('span', { class: 'gh-ext' }, '↗')),
      );
      return;
    }
    this.el.className = 'gh-card';
    if (!this.open) {
      this.set(
        h('div', { class: 'gh-title' }, ghIcon(), 'Not on GitHub yet'),
        h('p', {}, s.repo ? "Put this repository on GitHub: a new repository there, with this one's commits pushed to it." : 'Put this folder on GitHub: Raylith makes it a git repository with a first commit, then a new GitHub repository, and pushes it.'),
        h('button', { class: 'btn primary small', onclick: () => void this.startPublish() }, 'Publish to GitHub…'),
      );
      return;
    }
    const cancel = h('button', { class: 'btn small ghost', onclick: () => { this.open = false; clearInterval(this.poll); this.render(); } }, 'Cancel');
    const err = this.error ? h('div', { class: 'gh-error' }, this.error) : null;
    if (!s.gh.installed) {
      const cmd = s.gh.installCmd;
      this.set(
        h('div', { class: 'gh-title' }, ghIcon(), 'Needs the GitHub CLI'),
        h('p', {}, `Publishing uses GitHub's own command-line tool (gh) on ${this.hooks.hostName}, signed in to your account.`),
        h('div', { class: 'gh-actions' },
          cmd
            ? h('button', { class: 'btn primary small', title: cmd, onclick: () => void this.inTerminal(cmd, (x) => x.gh.installed) }, 'Install GitHub CLI')
            : h('button', { class: 'btn primary small', onclick: () => void openUrl('https://github.com/cli/cli#installation') }, 'How to install gh ↗'),
          cancel),
        cmd ? h('code', { class: 'setup-cmd' }, cmd) : null,
        err,
      );
      return;
    }
    if (!s.gh.loggedIn) {
      this.set(
        h('div', { class: 'gh-title' }, ghIcon(), 'Sign in to GitHub'),
        h('p', {}, 'Sign in once in the terminal below: it shows a one-time code and opens github.com/login/device, where you paste it. Then come back here.'),
        h('div', { class: 'gh-actions' },
          h('button', { class: 'btn primary small', onclick: () => void this.inTerminal(s.gh.loginCmd!, (x) => x.gh.loggedIn) }, 'Sign in to GitHub'),
          cancel),
        err,
      );
      return;
    }
    // the form
    const name = h('input', { class: 'gh-input', value: this.name, spellcheck: 'false', oninput: (e: Event) => (this.name = (e.target as HTMLInputElement).value) });
    const desc = h('input', { class: 'gh-input', value: this.desc, placeholder: 'Description (optional)', oninput: (e: Event) => (this.desc = (e.target as HTMLInputElement).value) });
    const vis = (v: boolean, label: string, note: string) =>
      h('label', { class: 'gh-radio' },
        h('input', { type: 'radio', name: 'gh-vis', checked: this.priv === v, onchange: () => (this.priv = v) }),
        h('span', {}, label), h('small', {}, note));
    const p = this.preview;
    const files = s.hasCommits
      ? h('p', { class: 'gh-note' }, 'Pushes your commits as they are. Uncommitted changes stay here until you commit them.')
      : !p
        ? h('p', { class: 'gh-note' }, 'Looking at what the first commit would include…')
        : h('div', { class: 'gh-preview' },
            h('div', { class: 'gh-note' }, `First commit: ${p.files.toLocaleString()} file${p.files === 1 ? '' : 's'}${p.bytes ? `, ${mb(p.bytes)}` : ''}${p.warnings.length ? '. These look like they don’t belong on GitHub; ticked ones are left out (added to .gitignore):' : '.'}`),
            ...p.warnings.map((w) =>
              h('label', { class: 'gh-warn', title: w.path },
                h('input', { type: 'checkbox', checked: this.exclude.has(w.path), disabled: !!w.block, onchange: (e: Event) => ((e.target as HTMLInputElement).checked ? this.exclude.add(w.path) : this.exclude.delete(w.path)) }),
                h('span', { class: 'gh-warn-path' }, w.path),
                h('small', {}, w.size ? `${w.why}, ${mb(w.size)}` : w.why))));
    this.set(
      h('div', { class: 'gh-title' }, ghIcon(), 'Publish to GitHub'),
      h('label', { class: 'gh-field' }, h('span', {}, `Repository name${s.gh.user ? ` (on ${s.gh.user})` : ''}`), name),
      desc,
      h('div', { class: 'gh-vis' }, vis(true, 'Private', 'only you and people you invite'), vis(false, 'Public', 'anyone can see it')),
      files,
      err,
      h('div', { class: 'gh-actions' },
        h('button', { class: 'btn primary small', disabled: this.busy || (!s.hasCommits && !p), onclick: () => void this.publish() }, this.busy ? 'Publishing…' : 'Create repository'),
        cancel),
    );
  }
}

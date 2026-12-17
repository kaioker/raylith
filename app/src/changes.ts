import type { Rpc } from './rpc';
import { basename, dirname, h } from './util';

interface Change {
  path: string;
  status: 'M' | 'A' | 'D' | 'R' | '?';
}

const labels: Record<string, string> = { M: 'modified', A: 'added', D: 'deleted', R: 'renamed', '?': 'new' };

/** The review surface: every file that differs from HEAD, click for a diff. */
export class Changes {
  count = 0;
  onCount: (n: number) => void = () => {};

  private list = h('div', { class: 'change-list' });

  constructor(private rpc: Rpc, el: HTMLElement, private onDiff: (path: string) => void, top?: HTMLElement) {
    el.replaceChildren(...(top ? [top] : []), this.list);
    this.refresh();
  }

  async refresh() {
    let res: { repo: boolean; changes: Change[] };
    try {
      res = await this.rpc.call('git.status');
    } catch (e) {
      this.list.replaceChildren(h('div', { class: 'empty' }, String(e)));
      return;
    }
    this.count = res.changes.length;
    this.onCount(this.count);
    if (!res.repo) {
      this.list.replaceChildren(h('div', { class: 'empty' }, 'Not a git repository yet, so there are no changes to show.'));
      return;
    }
    if (!res.changes.length) {
      this.list.replaceChildren(h('div', { class: 'empty' }, 'No changes since the last commit.'));
      return;
    }
    this.list.replaceChildren(
      ...res.changes.map((c) =>
        h(
          'div',
          { class: 'change-row', title: `${c.path} (${labels[c.status]})`, onclick: () => this.onDiff(c.path) },
          h('span', { class: `status s-${c.status === '?' ? 'U' : c.status}` }, c.status === '?' ? 'U' : c.status),
          h('span', { class: 'change-name' }, basename(c.path)),
          h('span', { class: 'change-dir' }, dirname(c.path)),
          h('button', {
            class: 'icon-btn',
            title: c.status === '?' || c.status === 'A' ? 'Delete this new file' : 'Discard changes (back to HEAD)',
            onclick: async (e: Event) => {
              e.stopPropagation();
              const what = c.status === '?' || c.status === 'A' ? `Delete the new file ${c.path}?` : `Discard all changes to ${c.path}?`;
              if (!confirm(`${what} This can't be undone.`)) return;
              try {
                await this.rpc.call('git.revert', { path: c.path });
              } catch (err) {
                alert(String(err));
              }
              this.refresh();
            },
          }, '↺'),
        ),
      ),
    );
  }
}

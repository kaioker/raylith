import type { Rpc } from './rpc';
import { h } from './util';

// Renders Claude Code's stream-json output (forwarded raw by raylithd as
// "agent" events) and sends messages, permission answers and interrupts.
//
// raylithd keeps running when the app disconnects, so on start the pane
// attaches: the daemon replies with the conversation so far (replayed through
// the same renderers), then streams new events. Your own messages come back as
// "agent.user" events, so every window on the project shows them.

interface Status {
  running: boolean;
  busy: boolean;
  sessionId: string;
}

interface Hooks {
  root: string;
  sessionKey: string;
  openFile: (path: string) => void;
  showDiff: (path: string) => void;
  onTurnEnd: () => void;
}

const EDIT_TOOLS = new Set(['Edit', 'MultiEdit', 'Write', 'NotebookEdit']);

export class AgentPane {
  private log: HTMLElement;
  private input: HTMLTextAreaElement;
  private statusEl: HTMLElement;
  private stopBtn: HTMLButtonElement;
  private live: HTMLElement | null = null; // text streaming in before the final message arrives
  private toolCards = new Map<string, HTMLElement>();
  private permCards = new Map<string, HTMLElement>();
  private turnStart = 0;
  private banner = ''; // last "Claude Code x · model · mode" line shown; the CLI resends it every turn
  private lastText = ''; // last assistant text block, so an error result doesn't repeat it
  private replaying = false; // rendering history from agent.attach

  constructor(private rpc: Rpc, root: HTMLElement, private hooks: Hooks) {
    this.statusEl = h('span', { class: 'agent-status' }, 'idle');
    this.stopBtn = h('button', { class: 'btn small', hidden: true, onclick: () => this.rpc.call('agent.interrupt') }, 'Stop');
    const newBtn = h('button', { class: 'btn small ghost', title: 'Start a new conversation', onclick: () => this.newSession() }, 'New');
    this.log = h('div', { class: 'agent-log' });
    this.input = h('textarea', {
      class: 'agent-input',
      rows: 3,
      placeholder: 'Ask Claude…  (Enter to send, Shift+Enter for a new line)',
    });
    this.input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        this.send();
      }
    });
    root.append(
      h('div', { class: 'pane-header' }, h('span', { class: 'pane-title' }, 'Claude'), this.statusEl, h('span', { class: 'spacer' }), this.stopBtn, newBtn),
      this.log,
      h('div', { class: 'agent-compose' }, this.input),
    );

    const handlers: Record<string, (data: any) => void> = {
      agent: (m) => this.onMessage(m),
      'agent.user': (u) => this.append(h('div', { class: 'msg user' }, u.text)),
      'agent.status': (st) => this.onStatus(st),
      'agent.exit': (e) => this.onExit(e),
      'agent.permission.resolved': (r) => this.resolvePermission(r.requestId, r.allow),
      'agent.reset': () => this.clear(),
    };
    for (const [name, fn] of Object.entries(handlers)) rpc.on(name, fn);
    this.attach(handlers);
  }

  private async attach(handlers: Record<string, (data: any) => void>) {
    let res: { status: Status; history: { event: string; data: any }[]; truncated: boolean };
    try {
      res = await this.rpc.call('agent.attach');
    } catch {
      return; // an older raylithd without attach: it broadcasts to everyone anyway
    }
    this.clear();
    this.replaying = true;
    if (res.truncated) this.note('Earlier messages were trimmed.');
    for (const ev of res.history) {
      try {
        handlers[ev.event]?.(ev.data);
      } catch (e) {
        console.error('replay', ev, e);
      }
    }
    this.replaying = false;
    this.onStatus(res.status);
    if (res.history.length) {
      this.log.scrollTop = this.log.scrollHeight;
      if (res.status.busy) this.note('Claude kept working while you were away; still going.');
      this.hooks.onTurnEnd();
      return;
    }
    // Fresh daemon: resume the last conversation from Claude Code's own session store.
    const saved = localStorage.getItem(this.hooks.sessionKey);
    if (saved) {
      const st = await this.rpc.call<Status>('agent.resume', { sessionId: saved });
      if (st.sessionId === saved) this.note(`Continuing your last conversation (earlier messages aren't shown). Click New to start fresh.`);
    }
  }

  private onExit(e: { error?: string; stderr?: string }) {
    if (e.error && !/signal: killed/.test(e.error)) {
      this.append(h('div', { class: 'msg error' }, h('b', {}, 'claude exited: '), e.error, e.stderr ? h('pre', {}, e.stderr.trim()) : null));
    }
  }

  private clear() {
    this.log.replaceChildren();
    this.toolCards.clear();
    this.permCards.clear();
    this.live = null;
    this.banner = '';
    this.lastText = '';
  }

  focus() {
    this.input.focus();
  }

  private async send() {
    const text = this.input.value.trim();
    if (!text) return;
    this.input.value = ''; // the daemon echoes it back as agent.user
    try {
      await this.rpc.call('agent.send', { text });
    } catch (e) {
      this.append(h('div', { class: 'msg error' }, String((e as Error).message)));
    }
  }

  private async newSession() {
    await this.rpc.call('agent.new'); // the daemon sends agent.reset to every window
    localStorage.removeItem(this.hooks.sessionKey);
    this.clear();
  }

  private onStatus(s: Status) {
    if (s.sessionId) localStorage.setItem(this.hooks.sessionKey, s.sessionId);
    this.stopBtn.hidden = !s.busy;
    // a permission card still open (e.g. replayed after a reconnect) means Claude waits on you
    this.statusEl.textContent = !s.busy ? 'idle' : this.permCards.size ? 'waiting for you' : 'working…';
    this.statusEl.classList.toggle('busy', s.busy);
    if (s.busy && !this.turnStart) this.turnStart = Date.now();
  }

  // ---- rendering ---------------------------------------------------------

  private atBottom() {
    return this.log.scrollHeight - this.log.scrollTop - this.log.clientHeight < 40;
  }

  private append(el: HTMLElement) {
    const stick = this.atBottom();
    this.log.append(el);
    if (stick) this.log.scrollTop = this.log.scrollHeight;
  }

  private note(text: string) {
    this.append(h('div', { class: 'msg note' }, text));
  }

  private rel(p: string): string {
    if (typeof p !== 'string') return '';
    const norm = p.replace(/\\/g, '/');
    const root = this.hooks.root.replace(/\\/g, '/').replace(/\/$/, '');
    return norm.startsWith(root + '/') ? norm.slice(root.length + 1) : norm;
  }

  private onMessage(m: any) {
    // Subagent traffic (parent_tool_use_id set) is folded into its Task card.
    if (m.parent_tool_use_id && m.type !== 'control_request') return;

    switch (m.type) {
      case 'system':
        if (m.subtype === 'init') {
          const banner = `Claude Code ${m.claude_code_version ?? ''} · ${m.model ?? ''} · ${m.permissionMode ?? ''} mode`;
          if (banner !== this.banner) this.note(banner); // only when it changes (new session, model or mode)
          this.banner = banner;
        }
        break;

      case 'stream_event': {
        const ev = m.event;
        if (ev?.type === 'content_block_delta' && ev.delta?.type === 'text_delta') {
          if (!this.live) {
            this.live = h('div', { class: 'msg assistant live' });
            this.append(this.live);
          }
          const stick = this.atBottom();
          this.live.textContent += ev.delta.text;
          if (stick) this.log.scrollTop = this.log.scrollHeight;
        }
        break;
      }

      case 'assistant':
        for (const block of m.message?.content ?? []) {
          if (block.type === 'text' && block.text?.trim()) {
            this.live?.remove();
            this.live = null;
            this.lastText = block.text.trim();
            this.append(h('div', { class: 'msg assistant', innerHTML: markdown(block.text) }));
          } else if (block.type === 'tool_use') {
            this.live?.remove();
            this.live = null;
            this.renderToolUse(block);
          }
        }
        break;

      case 'user':
        for (const block of Array.isArray(m.message?.content) ? m.message.content : []) {
          if (block.type === 'tool_result') this.renderToolResult(block);
        }
        break;

      case 'control_request':
        if (m.request?.subtype === 'can_use_tool') this.renderPermission(m.request_id, m.request);
        break;

      case 'result': {
        this.live = null;
        // duration_ms is right for replayed turns too; the local timer is a fallback
        const secs = typeof m.duration_ms === 'number' ? (m.duration_ms / 1000).toFixed(1) : this.turnStart && !this.replaying ? ((Date.now() - this.turnStart) / 1000).toFixed(1) : null;
        this.turnStart = 0;
        if (m.is_error || (m.subtype && m.subtype !== 'success')) {
          // Errors such as an expired login arrive as subtype "success" with is_error set,
          // so say "failed" and give the reason, not the subtype.
          const reason = typeof m.result === 'string' ? m.result.trim() : '';
          const subtype = m.subtype && m.subtype !== 'success' ? m.subtype.replace(/_/g, ' ') : '';
          const detail = reason && reason !== this.lastText ? reason : subtype;
          this.lastText = '';
          this.append(h('div', { class: 'msg error' }, `Turn failed${detail ? ': ' + detail : ''}${secs ? ` · ${secs}s` : ''}`));
        } else {
          this.append(h('div', { class: 'turn-end' }, `done${secs ? ` · ${secs}s` : ''}`));
        }
        if (!this.replaying) this.hooks.onTurnEnd();
        break;
      }
    }
  }

  private summarize(name: string, input: any): string {
    if (!input) return '';
    if (input.command) return input.command;
    if (input.file_path) return this.rel(input.file_path);
    if (input.notebook_path) return this.rel(input.notebook_path);
    if (input.pattern) return input.pattern + (input.path ? `  in ${this.rel(input.path)}` : '');
    if (input.url) return input.url;
    if (input.query) return input.query;
    if (input.description) return input.description;
    if (name === 'TodoWrite' && Array.isArray(input.todos)) return `${input.todos.length} items`;
    return '';
  }

  private fileLink(name: string, input: any): HTMLElement | null {
    const p = input?.file_path ?? input?.notebook_path;
    if (!p) return null;
    const rel = this.rel(p);
    if (rel.startsWith('/') || /^[a-zA-Z]:/.test(rel)) return null; // outside the project
    const diff = EDIT_TOOLS.has(name);
    return h('button', {
      class: 'link',
      title: diff ? 'Show diff' : 'Open file',
      onclick: (e: Event) => {
        e.stopPropagation();
        diff ? this.hooks.showDiff(rel) : this.hooks.openFile(rel);
      },
    }, diff ? 'diff' : 'open');
  }

  private renderToolUse(block: any) {
    const details = h('pre', { class: 'tool-detail', hidden: true }, toolDetail(block.name, block.input));
    const card = h(
      'div',
      { class: 'tool' },
      h(
        'div',
        { class: 'tool-head', onclick: () => (details.hidden = !details.hidden) },
        h('span', { class: 'tool-name' }, block.name),
        h('span', { class: 'tool-sum' }, this.summarize(block.name, block.input)),
        this.fileLink(block.name, block.input),
      ),
      details,
    );
    this.toolCards.set(block.id, card);
    this.append(card);
  }

  private renderToolResult(block: any) {
    const card = this.toolCards.get(block.tool_use_id);
    if (!card) return;
    let text = typeof block.content === 'string'
      ? block.content
      : (block.content ?? []).map((c: any) => (c.type === 'text' ? c.text : `[${c.type}]`)).join('\n');
    if (text.length > 4000) text = text.slice(0, 4000) + `\n… (${text.length - 4000} more characters)`;
    card.classList.add(block.is_error ? 'failed' : 'ok');
    card.append(h('pre', { class: 'tool-result', hidden: !block.is_error }, text));
    card.querySelector('.tool-head')!.addEventListener('click', () => {
      const r = card.querySelector<HTMLElement>('.tool-result');
      const d = card.querySelector<HTMLElement>('.tool-detail');
      if (r && d) r.hidden = d.hidden;
    });
  }

  private renderPermission(requestId: string, req: any) {
    const answer = (allow: boolean) => this.rpc.call('agent.permission', { requestId, allow }).catch((e) => alert(String(e)));
    const card = h(
      'div',
      { class: 'perm' },
      h('div', { class: 'perm-title' }, `Allow ${req.display_name ?? req.tool_name}?`),
      h('div', { class: 'perm-sum' }, req.description || this.summarize(req.tool_name, req.input)),
      h('pre', { class: 'tool-detail' }, toolDetail(req.tool_name, req.input)),
      h(
        'div',
        { class: 'perm-actions' },
        h('button', { class: 'btn primary', onclick: () => answer(true) }, 'Allow'),
        h('button', { class: 'btn', onclick: () => answer(false) }, 'Deny'),
      ),
    );
    this.permCards.set(requestId, card);
    this.append(card);
    this.statusEl.textContent = 'waiting for you';
  }

  private resolvePermission(requestId: string, allow: boolean) {
    const card = this.permCards.get(requestId);
    if (!card) return;
    this.permCards.delete(requestId);
    card.classList.add('resolved');
    card.querySelector('.perm-actions')?.replaceWith(h('div', { class: 'perm-done' }, allow ? 'Allowed' : 'Denied'));
    card.querySelector('.tool-detail')?.setAttribute('hidden', '');
    this.statusEl.textContent = 'working…';
  }
}

function toolDetail(name: string, input: any): string {
  if (!input) return '';
  if (name === 'Bash') return input.command;
  if (name === 'Edit') return `${input.file_path}\n--- old\n${input.old_string}\n+++ new\n${input.new_string}`;
  if (name === 'Write') return `${input.file_path}\n${String(input.content ?? '').slice(0, 3000)}`;
  return JSON.stringify(input, null, 2);
}

/** Deliberately tiny markdown: code fences, inline code, bold, links as text. */
function markdown(src: string): string {
  const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  return src
    .split(/```/)
    .map((chunk, i) => {
      if (i % 2 === 1) {
        const nl = chunk.indexOf('\n');
        return `<pre class="code">${esc(nl >= 0 ? chunk.slice(nl + 1) : chunk)}</pre>`;
      }
      return esc(chunk)
        .replace(/`([^`\n]+)`/g, '<code>$1</code>')
        .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>')
        .replace(/^#{1,6} (.*)$/gm, '<b>$1</b>');
    })
    .join('');
}

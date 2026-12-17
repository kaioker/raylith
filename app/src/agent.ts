import type { Rpc } from './rpc';
import { h } from './util';
import { type ClaudeHost, setupCard } from './claude';
import type { AgentSummary } from './statusbar';
import { droppedFiles, hasFiles, upload } from './upload';
import { Composer, type Outgoing } from './composer';

// The Claude pane: several conversations ("sessions") at once, each its own
// headless `claude` on the host. raylithd keeps them running when the app
// disconnects; this pane attaches, lists them, and shows one at a time
// (agent.open replays its conversation, then streams it).
//
// Claude Code's stream-json output is forwarded raw as "agent" events; your
// own messages come back as "agent.user" (so every window shows them), and
// get a uuid once Claude has them: that is the point "Rewind" goes back to.

export interface SessionInfo {
  sid: string;
  title: string;
  claudeId: string;
  running: boolean;
  busy: boolean;
  waiting: boolean;
  mode: string;
  model: string;
  created: number;
  updated: number;
  context?: { used: number; max: number; pct: number };
}

interface UserMsg {
  sid: string;
  n: number;
  text: string;
  context?: string[];
  images?: { mediaType: string; data: string }[];
  uuid?: string;
  forkAt?: string;
}

export interface EditorContext {
  path: string;
  selection: { start: number; end: number; text: string } | null;
}

export interface Review {
  id: string;
  path: string;
  original: string;
  proposed: string;
  onAccept: (content: string) => void;
  onReject: () => void;
}

interface Hooks {
  root: string;
  label: string; // identifies this host + folder in localStorage
  openFile: (path: string) => void;
  showDiff: (path: string) => void;
  onTurnEnd: () => void;
  editorContext: () => EditorContext | null;
  onEditorContext: (cb: () => void) => void;
  treeSelection: () => string[];
  onTreeSelection: (cb: () => void) => void;
  review: (r: Review) => void;
  closeReview: (id: string) => void;
  onState: (state: 'waiting' | 'busy' | 'idle') => void; // for the Claude tab
  claude: ClaudeHost; // Claude Code on this host: install, login, usage, commands
  hostName: string;
  runInTerminal: (cmd: string) => Promise<void>;
  onSummary: (s: AgentSummary) => void; // for the status bar
}

const EDIT_TOOLS = new Set(['Edit', 'MultiEdit', 'Write', 'NotebookEdit']);

/** New conversations start in Auto: Claude decides what needs asking. */
export const DEFAULT_MODE = 'auto';
export const MODES: [string, string][] = [
  ['default', 'Ask before edits'],
  ['acceptEdits', 'Edit automatically'],
  ['plan', 'Plan mode'],
  ['auto', 'Auto'],
];
export const MODELS: [string, string][] = [
  ['', 'Default model'],
  ['opus', 'Opus'],
  ['sonnet', 'Sonnet'],
  ['haiku', 'Haiku'],
];

export class AgentPane {
  private sessions = new Map<string, SessionInfo>();
  private current: string | null = null; // null: a new conversation, created when you send
  private log: HTMLElement;
  private statusEl: HTMLElement;
  private stopBtn: HTMLButtonElement;
  private sessionTitle: HTMLElement;
  private sessionDot: HTMLElement;
  private othersEl: HTMLElement;
  private menu: HTMLElement;
  private meter: HTMLElement;
  private composer: Composer;
  private past: { claudeId: string; title: string; updated: number }[] | null = null;

  // the conversation on screen
  private live: HTMLElement | null = null; // text streaming in before the final message arrives
  private liveThinking: { el: HTMLElement; body: HTMLElement; label: HTMLElement; start: number; secs?: number } | null = null;
  private toolCards = new Map<string, HTMLElement>();
  private permCards = new Map<string, HTMLElement>();
  private reviewers = new Map<string, () => void>(); // open edit prompts -> show their diff
  private userBubbles = new Map<number, HTMLElement>();
  private turnStart = 0;
  private banner = ''; // last "Claude Code x · model" line shown; the CLI resends it every turn
  private lastText = ''; // last assistant text block, so an error result doesn't repeat it
  private replaying = false;
  private openSeq = 0;
  private sawInit = false; // a conversation told us its commands (they win over the probe's)

  constructor(private rpc: Rpc, root: HTMLElement, private hooks: Hooks) {
    this.statusEl = h('span', { class: 'agent-status' }, '');
    this.stopBtn = h('button', { class: 'btn small', hidden: true, onclick: () => this.current && this.rpc.call('agent.interrupt', { sid: this.current }) }, 'Stop');
    this.sessionDot = h('span', { class: 'sdot' });
    this.sessionTitle = h('span', { class: 'session-title' }, 'New conversation');
    this.othersEl = h('span', { class: 'session-others', hidden: true });
    const sessionBtn = h('button', { class: 'session-btn', title: 'Conversations', onclick: (e: Event) => { e.stopPropagation(); this.toggleMenu(); } },
      this.sessionDot, this.sessionTitle, this.othersEl, h('span', { class: 'caret' }, '▾'));
    const newBtn = h('button', { class: 'btn small ghost', title: 'New conversation (the others keep running)', onclick: () => this.newConversation() }, 'New');
    this.meter = h('span', { class: 'ctx-meter', hidden: true });
    this.menu = h('div', { class: 'session-menu', hidden: true });
    document.addEventListener('click', (e) => {
      if (!this.menu.hidden && !this.menu.contains(e.target as Node)) this.menu.hidden = true;
    });
    this.log = h('div', { class: 'agent-log' });

    this.composer = new Composer(rpc, {
      root: hooks.root,
      editorContext: hooks.editorContext,
      onEditorContext: hooks.onEditorContext,
      treeSelection: hooks.treeSelection,
      onTreeSelection: hooks.onTreeSelection,
      send: (out) => this.send(out),
      setMode: (mode) => this.configure({ mode }),
      setModel: (model) => this.configure({ model }),
      slash: (name, args) => this.slash(name, args),
    });
    // the / menu works before the first message: the host's commands come from a probe
    const probeCommands = () => {
      const p = hooks.claude.probe;
      if (p && !this.sawInit) this.composer.setCommands(p.commands, p.termCommands);
    };
    hooks.claude.onChange(probeCommands);
    this.composer.setCommands([]);
    this.dropAttachments(root);
    root.append(
      h('div', { class: 'pane-header agent-header' }, sessionBtn, this.statusEl, h('span', { class: 'spacer' }), this.meter, this.stopBtn, newBtn),
      this.menu,
      setupCard(hooks.claude, hooks.hostName, hooks.runInTerminal),
      this.log,
      this.composer.el,
    );

    const conv = (fn: (d: any) => void) => (d: any) => {
      if (d?.sid === this.current) fn(d);
    };
    rpc.on('agent', conv((d) => this.onMessage(d.m)));
    rpc.on('agent.user', conv((u) => this.renderUser(u)));
    rpc.on('agent.user.uuid', conv((u) => this.setCheckpoint(u.n, u.uuid)));
    rpc.on('agent.exit', conv((e) => this.onExit(e)));
    rpc.on('agent.permission.resolved', conv((r) => this.resolvePermission(r.requestId, r.allow, r)));
    rpc.on('agent.reload', conv(() => this.current && this.open(this.current)));
    rpc.on('agent.status', (s: SessionInfo) => this.onStatus(s));
    rpc.on('agent.closed', ({ sid }: { sid: string }) => this.onClosed(sid));
    this.attach();
  }

  focus() {
    this.composer.focus();
  }

  addSnippet(label: string, text: string) {
    this.composer.addSnippet(label, text);
  }

  mention(paths: string[]) {
    this.composer.mention(paths);
  }

  // ---- sessions ----------------------------------------------------------

  private get viewKey() {
    return `raylith.view:${this.hooks.label}`;
  }
  private get lastClaudeKey() {
    return `raylith.session:${this.hooks.label}`;
  }

  private async attach() {
    let res: { sessions?: SessionInfo[] };
    try {
      res = await this.rpc.call('agent.attach');
    } catch {
      res = {};
    }
    if (!res.sessions) {
      this.note('This raylithd is older than the app. Reconnect when Claude is idle to update it.');
      return;
    }
    for (const s of res.sessions) this.sessions.set(s.sid, s);
    const saved = localStorage.getItem(this.viewKey);
    const live = [...this.sessions.values()].sort((a, b) => b.updated - a.updated);
    const pick = (saved && this.sessions.get(saved)) || live[0];
    if (pick) {
      await this.open(pick.sid);
      if (pick.busy) this.note('Claude kept working while you were away; still going.');
      return;
    }
    // Fresh daemon: reopen the last conversation from Claude Code's own session store.
    const claudeId = localStorage.getItem(this.lastClaudeKey);
    if (claudeId) {
      try {
        const s = await this.rpc.call<SessionInfo>('agent.resumePast', { claudeId, mode: this.composer.mode, model: this.composer.model });
        this.sessions.set(s.sid, s);
        await this.open(s.sid);
        this.note('Continuing your last conversation. Click New to start another.');
        return;
      } catch {
        /* gone: start empty */
      }
    }
    this.showEmpty();
  }

  private async open(sid: string) {
    const seq = ++this.openSeq;
    const res = await this.rpc.call<{ session: SessionInfo; history: { event: string; data: any }[]; truncated: boolean }>('agent.open', { sid });
    if (seq !== this.openSeq) return; // a later switch won
    this.closeReviews();
    this.current = sid;
    localStorage.setItem(this.viewKey, sid);
    this.sessions.set(sid, res.session);
    this.clear();
    this.replaying = true;
    if (res.truncated) this.note('Earlier messages are not shown.');
    for (const ev of res.history) {
      try {
        if (ev.event === 'agent') this.onMessage(ev.data.m);
        else if (ev.event === 'agent.user') this.renderUser(ev.data);
        else if (ev.event === 'agent.exit') this.onExit(ev.data);
        else if (ev.event === 'agent.permission.resolved') this.resolvePermission(ev.data.requestId, ev.data.allow, ev.data);
      } catch (e) {
        console.error('replay', ev, e);
      }
    }
    this.replaying = false;
    this.log.scrollTop = this.log.scrollHeight;
    this.refreshHeader();
    this.hooks.onTurnEnd();
    // edits still waiting on you open as diffs again
    for (const show of this.reviewers.values()) show();
  }

  private showEmpty() {
    this.closeReviews();
    this.current = null;
    localStorage.removeItem(this.viewKey);
    this.clear();
    this.refreshHeader();
  }

  newConversation() {
    if (!this.userBubbles.size) return this.focus(); // already empty
    this.showEmpty();
    this.focus();
  }

  private onStatus(s: SessionInfo) {
    this.sessions.set(s.sid, s);
    if (s.sid === this.current) {
      if (s.claudeId) localStorage.setItem(this.lastClaudeKey, s.claudeId);
      if (s.busy && !this.turnStart) this.turnStart = Date.now();
    }
    this.refreshHeader();
    if (!this.menu.hidden) this.renderMenu();
  }

  private onClosed(sid: string) {
    this.sessions.delete(sid);
    if (sid === this.current) {
      const next = [...this.sessions.values()].sort((a, b) => b.updated - a.updated)[0];
      next ? this.open(next.sid) : this.showEmpty();
    }
    this.refreshHeader();
    if (!this.menu.hidden) this.renderMenu(true);
  }

  private stateOf(s: SessionInfo | undefined): 'waiting' | 'busy' | 'idle' {
    if (!s) return 'idle';
    return s.waiting ? 'waiting' : s.busy ? 'busy' : 'idle';
  }

  private refreshHeader() {
    const s = this.current ? this.sessions.get(this.current) : undefined;
    const state = this.stateOf(s);
    this.sessionTitle.textContent = s?.title || 'New conversation';
    this.sessionDot.className = `sdot ${state}`;
    this.statusEl.textContent = state === 'waiting' ? 'waiting for you' : state === 'busy' ? 'working…' : '';
    this.statusEl.className = `agent-status ${state}`;
    this.stopBtn.hidden = state === 'idle';
    // the other conversations: how many, and whether one needs you
    const others = [...this.sessions.values()].filter((o) => o.sid !== this.current);
    const waiting = others.filter((o) => o.waiting).length;
    const busy = others.filter((o) => o.busy && !o.waiting).length;
    this.othersEl.hidden = !others.length;
    this.othersEl.textContent = `+${others.length}`;
    this.othersEl.className = `session-others ${waiting ? 'waiting' : busy ? 'busy' : ''}`;
    this.othersEl.title = `${others.length} other conversation${others.length === 1 ? '' : 's'}${waiting ? `, ${waiting} waiting for you` : busy ? `, ${busy} working` : ''}`;
    const c = s?.context;
    this.meter.hidden = !c;
    if (c) {
      this.meter.replaceChildren(h('span', { class: 'ctx-bar' }, h('span', { style: `width:${Math.min(100, c.pct)}%` })), `${c.pct}%`);
      this.meter.title = `Context: ${c.used.toLocaleString()} of ${c.max.toLocaleString()} tokens. Claude Code compacts the conversation when it gets full.`;
      this.meter.classList.toggle('high', c.pct >= 70);
    }
    this.composer.setSession(s ?? null);
    const all = [...this.sessions.values()];
    this.hooks.onSummary({
      current: s ?? null,
      working: all.filter((o) => o.busy && !o.waiting).length,
      waiting: all.filter((o) => o.waiting).length,
    });
    this.hooks.onState(all.some((o) => o.waiting) ? 'waiting' : all.some((o) => o.busy) ? 'busy' : 'idle');
  }

  private toggleMenu() {
    this.menu.hidden = !this.menu.hidden;
    if (!this.menu.hidden) this.renderMenu(true);
  }

  private async renderMenu(fetchPast = false) {
    const live = [...this.sessions.values()].sort((a, b) => b.updated - a.updated);
    const item = (s: SessionInfo) => {
      const state = this.stateOf(s);
      return h('div', { class: `smenu-item${s.sid === this.current ? ' current' : ''}`, onclick: () => { this.menu.hidden = true; this.open(s.sid); } },
        h('span', { class: `sdot ${state}` }),
        h('span', { class: 'smenu-title' }, s.title || 'New conversation'),
        h('span', { class: 'smenu-meta' }, state === 'waiting' ? 'waiting for you' : state === 'busy' ? 'working' : ago(s.updated)),
        h('button', { class: 'smenu-close', title: 'Close (stops Claude in this conversation; it stays under Past)', onclick: (e: Event) => {
          e.stopPropagation();
          if (s.busy && !confirm('Claude is working in this conversation. Stop it and close?')) return;
          this.rpc.call('agent.close', { sid: s.sid }).catch((err) => alert(String(err)));
        } }, '×'));
    };
    const pastEl = h('div', { class: 'smenu-past' }, h('div', { class: 'smenu-note' }, 'Loading…'));
    this.menu.replaceChildren(
      h('div', { class: 'smenu-item new', onclick: () => { this.menu.hidden = true; this.newConversation(); } }, h('span', { class: 'plus' }, '+'), h('span', { class: 'smenu-title' }, 'New conversation')),
      live.length ? h('div', { class: 'smenu-head' }, 'Open') : '',
      ...live.map(item),
      h('div', { class: 'smenu-head' }, 'Past conversations in this folder'),
      pastEl,
    );
    if (fetchPast || !this.past) {
      try {
        this.past = await this.rpc.call('agent.past');
      } catch (e) {
        pastEl.replaceChildren(h('div', { class: 'smenu-note' }, String((e as Error).message)));
        return;
      }
    }
    const liveIds = new Set(live.map((s) => s.claudeId));
    const rows = (this.past ?? []).filter((p) => !liveIds.has(p.claudeId));
    pastEl.replaceChildren(...(rows.length
      ? rows.map((p) => h('div', { class: 'smenu-item', onclick: () => this.resumePast(p.claudeId) },
          h('span', { class: 'sdot past' }), h('span', { class: 'smenu-title' }, p.title), h('span', { class: 'smenu-meta' }, ago(p.updated))))
      : [h('div', { class: 'smenu-note' }, 'None yet.')]));
  }

  private async resumePast(claudeId: string) {
    this.menu.hidden = true;
    try {
      const s = await this.rpc.call<SessionInfo>('agent.resumePast', { claudeId, mode: this.composer.mode, model: this.composer.model });
      this.sessions.set(s.sid, s);
      await this.open(s.sid);
    } catch (e) {
      alert(String((e as Error).message));
    }
  }

  private async configure(change: { mode?: string; model?: string }) {
    if (!this.current) return; // a new conversation starts with the composer's choice
    try {
      await this.rpc.call('agent.config', { sid: this.current, ...change });
    } catch (e) {
      this.append(h('div', { class: 'msg error' }, `Couldn't change that: ${(e as Error).message}`));
    }
  }

  // ---- drop files on the pane to attach them -------------------------------

  /**
   * Images go along as images; anything else (PDFs, logs, a folder) is
   * uploaded to .raylith/attachments on the host and @-mentioned, so Claude
   * reads it there. Files dragged from the tree are just mentioned.
   */
  private dropAttachments(root: HTMLElement) {
    const overlay = h('div', { class: 'drop-overlay', hidden: true }, h('div', {}, 'Drop to attach'), h('small', {}, 'Images go along with your message; other files upload to the host for Claude to read.'));
    root.append(overlay);
    let depth = 0;
    root.addEventListener('dragenter', (e) => {
      if (!hasFiles(e)) return;
      depth++;
      overlay.hidden = false;
    });
    root.addEventListener('dragleave', (e) => {
      if (!hasFiles(e)) return;
      if (--depth <= 0) {
        depth = 0;
        overlay.hidden = true;
      }
    });
    root.addEventListener('dragover', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer!.dropEffect = 'copy';
    });
    root.addEventListener('drop', async (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth = 0;
      overlay.hidden = true;
      const { files, tops } = await droppedFiles(e.dataTransfer!);
      // a lone image (or several) rides along as an image block
      const images = files.filter((f) => !f.rel.includes('/') && /^image\/(png|jpeg|gif|webp)$/.test(f.file.type));
      images.forEach((f) => void this.composer.addImage(f.file));
      const rest = files.filter((f) => !images.includes(f));
      if (rest.length) {
        const d = new Date();
        const pad = (n: number) => String(n).padStart(2, '0');
        const dir = `.raylith/attachments/${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`;
        // no spaces: an @mention ends at the first one
        const safe = (s: string) => s.replace(/\s+/g, '-');
        const done = await upload(this.rpc, rest.map((f) => ({ ...f, rel: f.rel.split('/').map(safe).join('/') })), dir, { ask: false });
        if (done?.length) {
          const restTops = tops.filter((t) => rest.some((f) => f.rel === t || f.rel.startsWith(t + '/')));
          this.composer.mention(restTops.map((t) => `${dir}/${safe(t)}`));
        }
      }
      this.composer.focus();
    });
  }

  // ---- commands Raylith handles itself -----------------------------------

  /** /clear, /resume, /model, ... : true when handled here (the rest go to Claude). */
  private slash(name: string, args: string): boolean {
    const st = this.hooks.claude.status;
    const claudeCmd = (sub: string) => (st?.loginCmd ? st.loginCmd.replace(/ auth login --claudeai$/, ' ' + sub) : null);
    switch (name) {
      case 'clear':
        this.newConversation();
        return true;
      case 'resume':
        this.menu.hidden = false;
        void this.renderMenu(true);
        return true;
      case 'plan':
        this.composer.choose({ mode: 'plan' });
        this.note('Plan mode: Claude plans first and asks before changing anything.');
        return true;
      case 'model': {
        if (!args) {
          this.composer.focusModel();
          return true;
        }
        const want = args.toLowerCase();
        const hit = MODELS.find(([v, l]) => v === want || l.toLowerCase() === want || (want === 'default' && v === ''));
        if (!hit) {
          this.note(`Unknown model "${args}". Try: ${MODELS.map(([v]) => v || 'default').join(', ')}.`);
          return true;
        }
        this.composer.choose({ model: hit[0] });
        this.note(`Model: ${hit[1]}`);
        return true;
      }
      case 'help': {
        const rows = this.composer.commandList();
        this.append(h('div', { class: 'msg help' },
          h('b', {}, 'Commands'),
          h('div', { class: 'help-list' }, ...rows.map(([c, d]) => h('div', { class: 'help-row' }, h('code', {}, `/${c}`), h('span', {}, d || 'custom command or skill')))),
          h('small', {}, 'Type / in the message box to pick one. Your own commands (.claude/commands) and skills are listed too.')));
        return true;
      }
      case 'login': {
        const cmd = st?.loginCmd;
        if (!cmd) this.note("Claude Code isn't installed on this host yet: use the Install button above.");
        else void this.hooks.runInTerminal(cmd);
        return true;
      }
      case 'doctor': {
        const cmd = claudeCmd('doctor');
        if (!cmd) this.note("Claude Code isn't installed on this host yet.");
        else void this.hooks.runInTerminal(cmd);
        return true;
      }
    }
    if (this.hooks.claude.probe?.termCommands.includes(name)) {
      this.note(`/${name} only works in Claude Code's own terminal screen: run claude in the terminal below for it.`);
      return true;
    }
    return false;
  }

  // ---- sending -----------------------------------------------------------

  private async send(out: Outgoing): Promise<boolean> {
    try {
      if (!this.current) {
        const s = await this.rpc.call<SessionInfo>('agent.new', { mode: this.composer.mode, model: this.composer.model });
        this.sessions.set(s.sid, s);
        await this.open(s.sid);
      }
      await this.rpc.call('agent.send', { sid: this.current, ...out });
      return true;
    } catch (e) {
      this.append(h('div', { class: 'msg error' }, String((e as Error).message)));
      return false;
    }
  }

  // ---- rendering ---------------------------------------------------------

  private clear() {
    this.log.replaceChildren();
    this.toolCards.clear();
    this.permCards.clear();
    this.reviewers.clear();
    this.userBubbles.clear();
    this.live = null;
    this.liveThinking = null;
    this.banner = '';
    this.lastText = '';
    this.turnStart = 0;
  }

  private onExit(e: { error?: string; stderr?: string }) {
    if (e.error && !/signal: killed/.test(e.error)) {
      this.append(h('div', { class: 'msg error' }, h('b', {}, 'claude exited: '), e.error, e.stderr ? h('pre', {}, e.stderr.trim()) : null));
    }
  }

  private atBottom() {
    return this.log.scrollHeight - this.log.scrollTop - this.log.clientHeight < 40;
  }

  private append(el: HTMLElement) {
    const stick = this.replaying || this.atBottom();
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

  private inProject(p: string) {
    const rel = this.rel(p);
    return !!rel && !rel.startsWith('/') && !/^[a-zA-Z]:/.test(rel);
  }

  private renderUser(u: UserMsg) {
    const chips = [
      ...(u.context ?? []).map((c) => h('span', { class: 'uchip' }, c)),
      ...(u.images ?? []).map((im) => h('img', { class: 'uimg', src: `data:${im.mediaType};base64,${im.data}`, alt: 'image' })),
    ];
    const bubble: HTMLElement = h('div', { class: 'msg user' }, chips.length ? h('div', { class: 'uchips' }, ...chips) : null, u.text);
    const rewind = h('button', { class: 'rewind-btn', title: 'Rewind to before this message', hidden: !u.uuid, onclick: () => this.rewind(u, bubble) }, 'Rewind');
    bubble.append(rewind);
    (bubble as any)._msg = u;
    this.userBubbles.set(u.n, bubble);
    this.append(bubble);
  }

  private setCheckpoint(n: number, uuid: string) {
    const b = this.userBubbles.get(n);
    if (!b) return;
    (b as any)._msg.uuid = uuid;
    b.querySelector<HTMLElement>('.rewind-btn')!.hidden = false;
  }

  private async rewind(u: UserMsg, bubble: HTMLElement) {
    if (!this.current || !u.uuid) return;
    this.log.querySelector('.rewind-card')?.remove();
    const sid = this.current;
    const card = h('div', { class: 'rewind-card' }, h('div', { class: 'perm-title' }, 'Rewind to before this message'), h('div', { class: 'perm-sum' }, 'Checking what changed…'));
    bubble.after(card);
    let dry: any;
    try {
      dry = await this.rpc.call('agent.rewind', { sid, uuid: u.uuid, dryRun: true });
    } catch (e) {
      card.replaceChildren(h('div', { class: 'perm-title' }, 'Can\'t rewind'), h('div', { class: 'perm-sum' }, (e as Error).message), h('button', { class: 'btn small', onclick: () => card.remove() }, 'OK'));
      return;
    }
    const files: string[] = dry.files?.filesChanged ?? [];
    const canFiles = !!dry.files?.canRewind && files.length > 0;
    const summary = canFiles
      ? h('div', { class: 'perm-sum' }, `Restores ${files.length} file${files.length === 1 ? '' : 's'} (+${dry.files.insertions ?? 0} −${dry.files.deletions ?? 0}):`,
          h('ul', { class: 'rewind-files' }, ...files.map((f) => h('li', {}, this.rel(f)))))
      : h('div', { class: 'perm-sum' }, dry.filesError ? `Files can't be restored: ${dry.filesError}` : dry.files && !dry.files.canRewind ? 'Files from this point can\'t be restored (no checkpoint).' : 'No file changes since this message.');
    const busy = !!this.sessions.get(sid)?.busy;
    const go = async (withFiles: boolean, conversation: boolean) => {
      card.querySelectorAll('button').forEach((b) => (b.disabled = true));
      try {
        const res = await this.rpc.call<any>('agent.rewind', { sid, uuid: u.uuid, files: withFiles, conversation });
        card.remove();
        if (conversation) {
          this.composer.setText(res.text ?? u.text);
          this.focus();
        } else {
          this.note(`Restored the code to before “${clip(u.text, 60)}”.`);
        }
        this.hooks.onTurnEnd();
      } catch (e) {
        card.querySelectorAll('button').forEach((b) => (b.disabled = false));
        alert(String((e as Error).message));
      }
    };
    card.replaceChildren(
      h('div', { class: 'perm-title' }, 'Rewind to before this message'),
      summary,
      busy ? h('div', { class: 'perm-sum warn' }, 'Claude is working: press Stop first.') : '',
      h('div', { class: 'perm-actions wrap' },
        h('button', { class: 'btn primary small', disabled: busy, onclick: () => go(canFiles, true) }, canFiles ? 'Code and conversation' : 'Rewind conversation'),
        canFiles ? h('button', { class: 'btn small', disabled: busy, onclick: () => go(false, true) }, 'Conversation only') : null,
        canFiles ? h('button', { class: 'btn small', disabled: busy, onclick: () => go(true, false) }, 'Code only') : null,
        h('button', { class: 'btn small ghost', onclick: () => card.remove() }, 'Cancel')),
      h('div', { class: 'perm-sum' }, 'Rewinding the conversation forks it: Claude forgets everything from this message on, and the message comes back to the input box.'),
    );
  }

  private onMessage(m: any) {
    // Subagent traffic (parent_tool_use_id set) is folded into its Task card.
    if (m.parent_tool_use_id && m.type !== 'control_request') return;

    switch (m.type) {
      case 'system':
        if (m.subtype === 'init') {
          const banner = `Claude Code ${m.claude_code_version ?? ''} · ${m.model ?? ''}`;
          if (banner !== this.banner) this.note(banner); // only when it changes (new session or model)
          this.banner = banner;
          if (Array.isArray(m.slash_commands)) {
            this.sawInit = true;
            this.composer.setCommands(m.slash_commands, Array.isArray(m.terminal_slash_commands) ? m.terminal_slash_commands : []);
          }
        }
        break;

      case 'stream_event': {
        const ev = m.event;
        if (ev?.type === 'content_block_start' && ev.content_block?.type === 'thinking') {
          this.startThinking();
        } else if (ev?.type === 'content_block_delta' && ev.delta?.type === 'thinking_delta') {
          if (!this.liveThinking) this.startThinking();
          const t = this.liveThinking!;
          const stick = this.atBottom();
          t.body.textContent += ev.delta.thinking ?? '';
          t.body.scrollTop = t.body.scrollHeight;
          if (stick) this.log.scrollTop = this.log.scrollHeight;
        } else if (ev?.type === 'content_block_stop' && this.liveThinking && this.liveThinking.secs === undefined) {
          this.liveThinking.secs = (Date.now() - this.liveThinking.start) / 1000;
        } else if (ev?.type === 'content_block_delta' && ev.delta?.type === 'text_delta') {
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
          if (block.type === 'thinking' || block.type === 'redacted_thinking') {
            this.finishThinking(block.type === 'thinking' ? String(block.thinking ?? '') : null);
          } else if (block.type === 'text' && block.text?.trim()) {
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
        if (!this.replaying) {
          this.hooks.onTurnEnd();
          void this.hooks.claude.refreshProbe(true); // usage moved
        }
        break;
      }
    }
  }

  // ---- thinking ------------------------------------------------------------

  private thinkingEl(open: boolean) {
    const label = h('span', { class: 'think-label' }, 'Thinking…');
    const preview = h('span', { class: 'think-preview' });
    const body = h('div', { class: 'think-body' });
    const el = h('div', { class: `thinking${open ? ' open' : ''}` }, h('div', { class: 'think-head', onclick: () => el.classList.toggle('open') }, h('span', { class: 'think-caret' }, '▸'), label, preview), body);
    return { el, body, label, preview };
  }

  private startThinking() {
    if (this.liveThinking) return;
    const t = this.thinkingEl(true);
    t.el.classList.add('live');
    this.liveThinking = { el: t.el, body: t.body, label: t.label, start: Date.now() };
    this.append(t.el);
  }

  /** The finished thinking block: collapses to a one-line preview you can open. */
  private finishThinking(text: string | null) {
    const live = this.liveThinking;
    this.liveThinking = null;
    const secs = live ? live.secs ?? (Date.now() - live.start) / 1000 : undefined;
    const t = this.thinkingEl(false);
    if (text === null) {
      t.label.textContent = 'Thinking hidden';
    } else if (!text.trim()) {
      live?.el.remove(); // this Claude Code doesn't share its thinking text
      return;
    } else {
      t.label.textContent = secs !== undefined && !this.replaying ? `Thought for ${secs < 10 ? secs.toFixed(1) : Math.round(secs)}s` : 'Thought';
      t.preview.textContent = text.replace(/\s+/g, ' ').trim();
      t.body.innerHTML = markdown(text);
    }
    if (live) live.el.replaceWith(t.el);
    else this.append(t.el);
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
    if (!p || !this.inProject(p)) return null;
    const rel = this.rel(p);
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

  // ---- permission prompts ------------------------------------------------

  private answer(requestId: string, decision: { allow: boolean; message?: string; updatedInput?: any; mode?: string }) {
    return this.rpc.call('agent.permission', { sid: this.current, requestId, ...decision }).catch((e) => alert(String((e as Error).message ?? e)));
  }

  /** "Tell Claude what to do instead": deny with your own words. */
  private feedback(requestId: string, label: string, placeholder: string): HTMLElement {
    const box = h('textarea', { class: 'perm-feedback', rows: 2, placeholder });
    const send = () => this.answer(requestId, { allow: false, message: box.value.trim() || undefined });
    const row = h('div', { class: 'perm-feedback-row', hidden: true }, box, h('button', { class: 'btn small', onclick: send }, 'Send'));
    box.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        send();
      }
    });
    const toggle = h('button', { class: 'btn small ghost', onclick: () => { row.hidden = !row.hidden; if (!row.hidden) box.focus(); } }, label);
    return h('div', { class: 'perm-feedback-wrap' }, toggle, row);
  }

  private renderPermission(requestId: string, req: any) {
    const tool = req.tool_name as string;
    const input = req.input ?? {};
    let card: HTMLElement;
    if (tool === 'ExitPlanMode') {
      card = h('div', { class: 'perm plan' },
        h('div', { class: 'perm-title' }, 'Claude\'s plan'),
        h('div', { class: 'plan-body', innerHTML: markdown(String(input.plan ?? '')) }),
        h('div', { class: 'perm-actions wrap' },
          h('button', { class: 'btn primary small', onclick: () => this.answer(requestId, { allow: true, mode: 'acceptEdits' }) }, 'Approve, edit automatically'),
          h('button', { class: 'btn small', onclick: () => this.answer(requestId, { allow: true, mode: 'default' }) }, 'Approve, ask before edits'),
          this.feedback(requestId, 'Keep planning…', 'What should change in the plan?')));
    } else if (tool === 'AskUserQuestion' && Array.isArray(input.questions)) {
      card = this.renderQuestions(requestId, input);
    } else {
      const isEdit = (tool === 'Edit' || tool === 'MultiEdit' || tool === 'Write') && !!input.file_path && this.inProject(input.file_path);
      card = h('div', { class: 'perm' },
        h('div', { class: 'perm-title' }, `Allow ${req.display_name ?? tool}?`),
        h('div', { class: 'perm-sum' }, req.description || this.summarize(tool, input)),
        h('pre', { class: 'tool-detail' }, toolDetail(tool, input)),
        h('div', { class: 'perm-actions wrap' },
          h('button', { class: 'btn primary small', onclick: () => this.answer(requestId, { allow: true }) }, 'Allow'),
          h('button', { class: 'btn small', onclick: () => this.answer(requestId, { allow: false }) }, 'Deny'),
          isEdit ? h('button', { class: 'btn small', onclick: () => this.openReview(requestId, tool, input) }, 'Review diff') : null,
          this.feedback(requestId, 'Tell Claude instead…', 'What should Claude do instead?')));
      if (isEdit) this.reviewers.set(requestId, () => this.openReview(requestId, tool, input));
    }
    this.permCards.set(requestId, card);
    this.append(card);
    // Edits open as a diff you can change before accepting (like the VS Code extension).
    if (!this.replaying) this.reviewers.get(requestId)?.();
  }

  private renderQuestions(requestId: string, input: any): HTMLElement {
    const answers: Record<string, string> = {};
    const qs = input.questions as { question: string; options?: { label: string; description?: string }[]; multiSelect?: boolean }[];
    const submit = () => this.answer(requestId, { allow: true, updatedInput: { ...input, answers } });
    const single = qs.length === 1 && !qs[0].multiSelect;
    return h('div', { class: 'perm ask' },
      ...qs.map((q) => {
        const opts = h('div', { class: 'ask-opts' });
        const other = h('input', { class: 'ask-other', placeholder: 'Something else…' });
        other.addEventListener('input', () => {
          answers[q.question] = other.value;
          opts.querySelectorAll('.ask-opt').forEach((o) => o.classList.remove('on'));
        });
        other.addEventListener('keydown', (e) => {
          if (e.key === 'Enter' && other.value.trim()) submit();
        });
        for (const o of q.options ?? []) {
          const btn: HTMLButtonElement = h('button', { class: 'ask-opt', title: o.description ?? '', onclick: () => {
            if (q.multiSelect) {
              btn.classList.toggle('on');
              answers[q.question] = [...opts.querySelectorAll('.ask-opt.on')].map((b) => b.getAttribute('data-label')).join(', ');
              return;
            }
            opts.querySelectorAll('.ask-opt').forEach((b) => b.classList.remove('on'));
            btn.classList.add('on');
            answers[q.question] = o.label;
            if (single) submit();
          } }, h('b', {}, o.label), o.description ? h('small', {}, o.description) : null);
          btn.setAttribute('data-label', o.label);
          opts.append(btn);
        }
        return h('div', { class: 'ask-q' }, h('div', { class: 'perm-title' }, q.question), opts, other);
      }),
      h('div', { class: 'perm-actions wrap' },
        single ? null : h('button', { class: 'btn primary small', onclick: submit }, 'Answer'),
        h('button', { class: 'btn small ghost', onclick: () => this.answer(requestId, { allow: false, message: 'The user declined to answer.' }) }, 'Skip')));
  }

  private async openReview(requestId: string, tool: string, input: any) {
    const path = this.rel(input.file_path);
    let original = '';
    try {
      const r = await this.rpc.call<{ content?: string }>('fs.read', { path });
      if (r.content === undefined) return; // binary or huge
      original = r.content;
    } catch {
      original = ''; // a new file
    }
    if (!this.permCards.has(requestId)) return; // answered meanwhile
    const proposed = applyEdit(tool, input, original);
    if (proposed === null) return; // can't reproduce Claude's edit here: the card still works
    this.hooks.review({
      id: requestId,
      path,
      original,
      proposed,
      onAccept: (content) => {
        if (content === proposed) return void this.answer(requestId, { allow: true });
        if (content === original) return void this.answer(requestId, { allow: false, message: 'The user reviewed this edit and rejected all of it.' });
        if (tool !== 'Write' && original === '') return void this.answer(requestId, { allow: true }); // a "create" edit can't be rewritten as a replace
        // Your version wins: the edit becomes "replace the whole file with what you accepted".
        const updatedInput = tool === 'Write'
          ? { ...input, content }
          : tool === 'MultiEdit'
            ? { file_path: input.file_path, edits: [{ old_string: original, new_string: content }] }
            : { file_path: input.file_path, old_string: original, new_string: content, replace_all: false };
        this.answer(requestId, { allow: true, updatedInput });
      },
      onReject: () => this.answer(requestId, { allow: false }),
    });
  }

  private closeReviews() {
    for (const id of this.permCards.keys()) this.hooks.closeReview(id);
  }

  private resolvePermission(requestId: string, allow: boolean, info: { edited?: boolean; message?: string } = {}) {
    this.hooks.closeReview(requestId);
    this.reviewers.delete(requestId);
    const card = this.permCards.get(requestId);
    if (!card) return;
    this.permCards.delete(requestId);
    card.classList.add('resolved');
    const what = allow ? (info.edited ? 'Allowed, with your changes' : 'Allowed') : info.message ? `Denied: “${clip(info.message, 120)}”` : 'Denied';
    card.querySelector('.perm-actions')?.replaceWith(h('div', { class: 'perm-done' }, what));
    card.querySelector('.tool-detail')?.setAttribute('hidden', '');
  }
}

/** What the file would contain after Claude's edit, or null if it can't be reproduced. */
export function applyEdit(tool: string, input: any, original: string): string | null {
  if (tool === 'Write') return String(input.content ?? '');
  const one = (text: string, e: { old_string: string; new_string: string; replace_all?: boolean }): string | null => {
    if (e.old_string === '') return text === '' ? e.new_string : null;
    const i = text.indexOf(e.old_string);
    if (i < 0) return null;
    if (e.replace_all) return text.split(e.old_string).join(e.new_string);
    return text.slice(0, i) + e.new_string + text.slice(i + e.old_string.length);
  };
  if (tool === 'Edit') return one(original, input);
  if (tool === 'MultiEdit' && Array.isArray(input.edits)) {
    let text: string | null = original;
    for (const e of input.edits) {
      text = one(text, e);
      if (text === null) return null;
    }
    return text;
  }
  return null;
}

function toolDetail(name: string, input: any): string {
  if (!input) return '';
  if (name === 'Bash') return input.command;
  if (name === 'Edit') return `${input.file_path}\n--- old\n${input.old_string}\n+++ new\n${input.new_string}`;
  if (name === 'Write') return `${input.file_path}\n${String(input.content ?? '').slice(0, 3000)}`;
  return JSON.stringify(input, null, 2);
}

function clip(s: string, n: number) {
  const t = s.replace(/\s+/g, ' ').trim();
  return t.length > n ? t.slice(0, n - 1) + '…' : t;
}

function ago(ms: number): string {
  const s = Math.max(0, (Date.now() - ms) / 1000);
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  if (s < 86400 * 7) return `${Math.floor(s / 86400)}d ago`;
  return new Date(ms).toLocaleDateString();
}

/** Deliberately tiny markdown: code fences, inline code, bold, headings. */
export function markdown(src: string): string {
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

import { MODELS, MODES, type SessionInfo } from './agent';
import { type ClaudeHost, type LimitWindow, usesSubscription } from './claude';
import type { Rpc } from './rpc';
import { debounce, h } from './util';
import { openUrl } from './windows';

/** What the agent pane reports for the status bar. */
export interface AgentSummary {
  current: SessionInfo | null;
  working: number;
  waiting: number;
}

const PLAN_URL = 'https://claude.ai/settings/billing';
const USAGE_URL = 'https://claude.ai/settings/usage';

// rate_limit_info window keys -> the line /usage prints for them
const WINDOW_LABEL: Record<string, string> = {
  five_hour: 'Current session',
  seven_day: 'Current week (all models)',
};

const short = (label: string) =>
  label
    .replace(/^Current session$/i, 'Session')
    .replace(/^Current week \(all models\)$/i, 'Week')
    .replace(/^Current week \((.+)\)$/i, 'Week · $1');

const level = (pct: number) => (pct >= 95 ? 'bad' : pct >= 80 ? 'warn' : '');

function bar(pct: number) {
  return h('span', { class: `sb-bar ${level(pct)}` }, h('span', { style: `width:${Math.max(2, Math.min(100, pct))}%` }));
}

/**
 * The bottom bar for a day of work: where you are (host, branch, changes),
 * Claude on this host (version, plan), the conversation (model, mode, context)
 * and what's left of your plan (usage windows, live from turns).
 */
export class StatusBar {
  el: HTMLElement;
  private conn: HTMLElement;
  private git: HTMLElement;
  private claude: HTMLElement;
  private conv: HTMLElement;
  private ctx: HTMLElement;
  private usage: HTMLElement;
  private agents: HTMLElement;
  private pop: HTMLElement;
  private branch = '';
  private changes = 0;
  private summary: AgentSummary = { current: null, working: 0, waiting: 0 };

  constructor(private rpc: Rpc, private host: ClaudeHost, hostLabel: string, private showClaude: () => void) {
    this.conn = h('span', { class: 'sb-item sb-conn', title: 'Connected' }, h('span', { class: 'sb-dot ok' }), hostLabel);
    this.git = h('span', { class: 'sb-item', hidden: true });
    this.claude = h('button', { class: 'sb-item sb-btn', onclick: () => this.openPlan() });
    this.conv = h('span', { class: 'sb-item', hidden: true });
    this.ctx = h('span', { class: 'sb-item', hidden: true });
    this.usage = h('button', { class: 'sb-item sb-btn', hidden: true, onclick: (e: Event) => (e.stopPropagation(), this.togglePop()) });
    this.agents = h('button', { class: 'sb-item sb-btn', hidden: true, onclick: () => this.showClaude() });
    this.pop = h('div', { class: 'sb-pop', hidden: true });
    document.addEventListener('click', (e) => {
      if (!this.pop.hidden && !this.pop.contains(e.target as Node)) this.pop.hidden = true;
    });
    this.el = h('footer', { class: 'statusbar' },
      this.conn, this.git,
      h('span', { class: 'spacer' }),
      this.agents, this.conv, this.ctx, this.usage, this.claude,
      this.pop);

    host.onChange(() => this.render());
    const refreshGit = debounce(() => void this.refreshGit(), 600);
    rpc.on('fs.changed', refreshGit);
    void this.refreshGit();
    this.render();
  }

  setConnected(ok: boolean) {
    this.conn.firstElementChild!.className = `sb-dot ${ok ? 'ok' : 'bad'}`;
    this.conn.title = ok ? 'Connected' : 'Connection lost';
    this.conn.classList.toggle('lost', !ok);
  }

  setChanges(n: number) {
    this.changes = n;
    this.renderGit();
  }

  setAgents(s: AgentSummary) {
    this.summary = s;
    this.render();
  }

  async refreshGit() {
    try {
      const st = await this.rpc.call<{ repo: boolean; branch?: string; changes: unknown[] }>('git.status');
      this.branch = st.repo ? st.branch || '' : '';
      this.changes = st.changes.length;
    } catch {
      this.branch = '';
    }
    this.renderGit();
  }

  private renderGit() {
    this.git.hidden = !this.branch;
    this.git.title = `Branch ${this.branch}${this.changes ? ` · ${this.changes} changed file${this.changes === 1 ? '' : 's'}` : ' · no changes'}`;
    this.git.replaceChildren(
      h('span', { class: 'sb-icon' }, '⎇'),
      this.branch,
      ...(this.changes ? [h('span', { class: 'sb-muted' }, ` · ${this.changes} changed`)] : []),
    );
  }

  /** The usage windows: /usage's, with live updates from turns laid over them. */
  private windows(): LimitWindow[] {
    const ws = (this.host.probe?.windows ?? []).map((w) => ({ ...w }));
    for (const [key, live] of Object.entries(this.host.limits?.unifiedWindows ?? {})) {
      if (typeof live.utilization !== 'number') continue;
      const label = WINDOW_LABEL[key];
      const pct = Math.round(live.utilization * 100);
      const w = label ? ws.find((x) => x.label === label) : undefined;
      if (w) w.pct = pct;
      else if (label) ws.push({ label, pct, resets: live.resetsAt ? new Date(live.resetsAt * 1000).toLocaleString([], { weekday: 'short', hour: 'numeric', minute: '2-digit' }) : undefined });
    }
    return ws;
  }

  private render() {
    const s = this.host.status;
    // Claude on this host
    this.claude.classList.remove('warn', 'bad');
    if (!s) {
      this.claude.textContent = 'Claude …';
      this.claude.title = 'Checking Claude Code on this host';
    } else if (!s.installed) {
      this.claude.textContent = 'Install Claude Code';
      this.claude.classList.add('warn');
      this.claude.title = "Claude Code isn't installed on this host: open the Claude tab to install it";
    } else if (!s.loggedIn) {
      this.claude.textContent = 'Claude: log in';
      this.claude.classList.add('warn');
      this.claude.title = "Claude Code isn't logged in on this host";
    } else {
      const plan = usesSubscription(s) ? (s.subscription ? s.subscription[0].toUpperCase() + s.subscription.slice(1) : 'Subscription') : 'API billing';
      this.claude.textContent = `Claude ${s.version ?? ''} · ${plan}`;
      if (!usesSubscription(s)) this.claude.classList.add('bad');
      this.claude.title = usesSubscription(s)
        ? `Claude Code ${s.version ?? ''} on this host, using your ${plan} subscription.\nClick to see your plan on claude.ai`
        : `Claude Code here is logged in with ${s.authMethod}: usage is billed per token, not your subscription.\nClick to see billing in the Claude Console`;
    }

    // the conversation on screen
    const c = this.summary.current;
    this.conv.hidden = !c;
    if (c) {
      const model = MODELS.find(([v]) => v === (c.model || ''))?.[1] ?? c.model;
      const mode = MODES.find(([v]) => v === (c.mode || 'default'))?.[1] ?? c.mode;
      this.conv.textContent = `${model} · ${mode}`;
      this.conv.title = 'Model and permission mode of this conversation (change them under the message box)';
    }
    const cx = c?.context;
    this.ctx.hidden = !cx;
    if (cx) {
      this.ctx.replaceChildren(h('span', { class: 'sb-muted' }, 'Context'), bar(cx.pct), `${cx.pct}%`);
      this.ctx.className = `sb-item ${level(cx.pct)}`;
      this.ctx.title = `Context: ${cx.used.toLocaleString()} of ${cx.max.toLocaleString()} tokens. Claude Code compacts the conversation when it fills up; /compact does it now, /clear starts fresh.`;
    }

    // other conversations
    const { working, waiting } = this.summary;
    this.agents.hidden = !working && !waiting;
    this.agents.className = `sb-item sb-btn ${waiting ? 'warn' : ''}`;
    this.agents.replaceChildren(
      h('span', { class: `sb-dot ${waiting ? 'wait' : 'busy'}` }),
      [waiting ? `${waiting} waiting for you` : '', working ? `${working} working` : ''].filter(Boolean).join(' · '),
    );

    // the plan's limits
    const ws = this.windows();
    const rejected = this.host.limits?.status === 'rejected';
    this.usage.hidden = !ws.length && !rejected;
    if (!this.usage.hidden) {
      const top = ws.reduce((a, b) => (b.pct > a.pct ? b : a), ws[0] ?? { label: 'Limit', pct: 100 });
      this.usage.className = `sb-item sb-btn ${rejected ? 'bad' : level(top.pct)}`;
      this.usage.replaceChildren(h('span', { class: 'sb-muted' }, short(top.label)), bar(rejected ? 100 : top.pct), rejected ? 'limit reached' : `${top.pct}%`);
      this.usage.title = ws.map((w) => `${w.label}: ${w.pct}% used${w.resets ? ` · resets ${w.resets}` : ''}`).join('\n') + '\nClick for details';
    }
    if (!this.pop.hidden) this.renderPop();
  }

  private togglePop() {
    this.pop.hidden = !this.pop.hidden;
    if (!this.pop.hidden) {
      this.renderPop();
      void this.host.refreshProbe(true);
    }
  }

  /** Your plan on Anthropic's site when Claude is set up here; the setup card when it isn't. */
  private openPlan() {
    const s = this.host.status;
    if (!s?.installed || !s.loggedIn) return this.showClaude();
    void openUrl(usesSubscription(s) ? PLAN_URL : 'https://console.anthropic.com/settings/billing');
  }

  private renderPop() {
    const p = this.host.probe;
    const ago = p ? Math.max(0, Math.round((Date.now() - p.at) / 60000)) : null;
    this.pop.replaceChildren(
      h('div', { class: 'sb-pop-title' }, 'Plan usage'),
      ...this.windows().map((w) => h('div', { class: 'sb-pop-row' },
        h('div', { class: 'sb-pop-label' }, w.label, h('span', { class: 'sb-muted' }, `${w.pct}%`)),
        bar(w.pct),
        w.resets ? h('div', { class: 'sb-pop-resets' }, `resets ${w.resets}`) : null)),
      h('div', { class: 'sb-pop-foot' },
        this.host.probeError ? h('span', { class: 'sb-bad' }, this.host.probeError) : h('span', { class: 'sb-muted' }, ago === null ? 'Checking…' : ago === 0 ? 'Updated just now' : `Updated ${ago} min ago`),
        h('span', { class: 'spacer' }),
        h('button', { class: 'btn small ghost', title: 'Your usage on claude.ai', onclick: () => void openUrl(USAGE_URL) }, 'claude.ai ↗'),
        h('button', { class: 'btn small ghost', onclick: () => void this.host.refreshProbe(true) }, 'Refresh')),
    );
  }
}

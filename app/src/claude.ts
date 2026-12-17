import type { Rpc } from './rpc';
import { h } from './util';

/** Claude Code on the connected host (daemon's claude.status). */
export interface ClaudeStatus {
  installed: boolean;
  path?: string;
  version?: string;
  loggedIn: boolean;
  authMethod?: string; // "claude.ai" = your subscription
  subscription?: string;
  installCmd: string;
  loginCmd?: string;
}

export interface LimitWindow {
  label: string;
  pct: number;
  resets?: string;
}

/** claude.probe: slash commands and /usage, without sending anything to the model. */
export interface Probe {
  commands: string[];
  termCommands: string[];
  windows: LimitWindow[];
  usage: string;
  at: number;
}

/** A turn's rate_limit_info (only the parts used here). */
export interface Limits {
  status?: string; // allowed, allowed_warning, rejected
  resetsAt?: number; // unix s
  rateLimitType?: string;
  unifiedWindows?: Record<string, { utilization?: number; resetsAt?: number; status?: string }>;
}

export const usesSubscription = (s: ClaudeStatus | null) => !!s?.loggedIn && (s.authMethod ?? 'claude.ai') === 'claude.ai';

/** Keeps what's known about Claude on this host, for the status bar, the composer and the setup card. */
export class ClaudeHost {
  status: ClaudeStatus | null = null;
  probe: Probe | null = null;
  probeError = '';
  limits: Limits | null = null;
  private subs = new Set<() => void>();
  private probing: Promise<void> | null = null;

  constructor(private rpc: Rpc) {
    rpc.on('claude.limits', (l: Limits) => {
      this.limits = l;
      this.changed();
    });
  }

  onChange(fn: () => void) {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  }

  private changed() {
    for (const fn of this.subs) fn();
  }

  get ready() {
    return !!this.status?.installed && !!this.status.loggedIn;
  }

  async start() {
    await this.refreshStatus();
    void this.refreshProbe();
    this.rpc.call<Limits | null>('claude.limits').then((l) => {
      if (l && !this.limits) {
        this.limits = l;
        this.changed();
      }
    }).catch(() => {});
    // the plan's limits move with every turn in any window; /usage keeps them honest
    setInterval(() => void this.refreshProbe(true), 5 * 60_000);
  }

  async refreshStatus() {
    try {
      this.status = await this.rpc.call<ClaudeStatus>('claude.status');
    } catch {
      this.status = null; // an older daemon without claude.status
    }
    this.changed();
    return this.status;
  }

  /** Re-reads usage and commands (the daemon runs at most one every 10s). */
  refreshProbe(fresh = false): Promise<void> {
    if (!this.ready) return Promise.resolve();
    if (!this.probing) {
      this.probing = this.rpc
        .call<Probe>('claude.probe', { fresh })
        .then((p) => {
          this.probe = p;
          this.probeError = '';
        })
        .catch((e) => {
          this.probeError = (e as Error).message;
        })
        .finally(() => {
          this.probing = null;
          this.changed();
        });
    }
    return this.probing;
  }
}

/**
 * The card shown in the Claude panel while this host has no usable Claude:
 * one button installs Claude Code (official installer, in the terminal) and goes
 * straight on to the subscription login; another just logs in.
 */
export function setupCard(host: ClaudeHost, hostLabel: string, runInTerminal: (cmd: string) => Promise<void>): HTMLElement {
  const el = h('div', { class: 'setup-card' });
  let step: 'idle' | 'installing' | 'login' = 'idle';
  let poll = 0;
  let notNow = false; // dismissed the API-billing warning

  const stopPoll = () => {
    clearInterval(poll);
    poll = 0;
  };
  const watch = () => {
    stopPoll();
    const started = Date.now();
    poll = window.setInterval(async () => {
      if (Date.now() - started > 15 * 60_000) return stopPoll();
      const s = await host.refreshStatus();
      if (step === 'installing' && s?.installed) {
        if (s.loggedIn) {
          stopPoll();
          void host.refreshProbe(true);
        } else void login();
      } else if (step === 'login' && usesSubscription(s)) {
        stopPoll();
        step = 'idle';
        void host.refreshProbe(true);
      }
    }, 3000);
  };
  const install = async () => {
    const s = host.status;
    if (!s) return;
    step = 'installing';
    render();
    await runInTerminal(s.installCmd);
    watch();
  };
  const login = async () => {
    const s = host.status;
    if (!s?.loginCmd) return;
    step = 'login';
    render();
    await runInTerminal(s.loginCmd);
    watch();
  };

  const render = () => {
    const s = host.status;
    const apiOnly = !!s?.loggedIn && !usesSubscription(s);
    el.hidden = !s || (step === 'idle' && (usesSubscription(s) || (apiOnly && notNow)));
    if (el.hidden || !s) return;
    if (step === 'installing') {
      el.replaceChildren(
        h('div', { class: 'setup-title' }, `Installing Claude Code on ${hostLabel}…`),
        h('p', {}, "The official installer is running in the terminal below. Raylith goes on to the login when it's done."),
      );
    } else if (step === 'login' || (s.installed && !s.loggedIn)) {
      el.replaceChildren(
        h('div', { class: 'setup-title' }, step === 'login' ? 'Log in to Claude' : `Claude Code isn't logged in on ${hostLabel}`),
        h('p', {}, step === 'login'
          ? 'In the terminal below: open the link it prints, sign in with your Claude account, then paste the code back into the terminal. This uses your Claude subscription.'
          : 'Log in once with your Claude subscription (Pro or Max). Raylith never uses an API key.'),
        step === 'login'
          ? h('button', { class: 'btn small', onclick: () => void login() }, 'Run the login again')
          : h('button', { class: 'btn primary', onclick: () => void login() }, 'Log in'),
      );
    } else if (!s.installed) {
      el.replaceChildren(
        h('div', { class: 'setup-title' }, `Claude Code isn't installed on ${hostLabel}`),
        h('p', {}, "One click installs it with Anthropic's official installer (into your home folder, no sudo), then logs in with your Claude subscription."),
        h('button', { class: 'btn primary', onclick: () => void install() }, 'Install Claude Code'),
        h('code', { class: 'setup-cmd', title: 'What runs in the terminal' }, s.installCmd),
      );
    } else {
      // logged in, but not with the subscription: it bills an API account
      el.replaceChildren(
        h('div', { class: 'setup-title' }, 'Claude here bills an API account'),
        h('p', {}, `Claude Code on ${hostLabel} is logged in with ${s.authMethod || 'an API key'}, so usage is charged per token. Log in with your Claude subscription instead?`),
        h('button', { class: 'btn primary', onclick: () => void login() }, 'Use my subscription'),
        h('button', { class: 'btn small ghost', onclick: () => ((notNow = true), render()) }, 'Not now'),
      );
    }
  };
  host.onChange(render);
  render();
  return el;
}

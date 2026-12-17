import { h } from './util';

/**
 * Shows what ssh asks for, in the window: touch your security key, its PIN,
 * a key passphrase, a password, or whether to trust a new host key. The native
 * shell runs as ssh's askpass helper and forwards each prompt here (askpass.rs).
 * One prompt at a time; others wait their turn.
 */
interface Prompt {
  id: number;
  prompt: string;
  kind: string; // "none" = notice only, "confirm" = yes/no, "" = text
}

export async function installSshPrompts() {
  if (!('__TAURI_INTERNALS__' in window)) return;
  const { listen } = await import('@tauri-apps/api/event');
  const { invoke } = await import('@tauri-apps/api/core');
  const queue: Prompt[] = [];
  let shown: { p: Prompt; el: HTMLElement } | null = null;

  const reply = (p: Prompt, answer: string | null) => {
    void invoke('ssh_prompt_reply', { id: p.id, answer });
    done(p.id);
  };
  const done = (id: number) => {
    const i = queue.findIndex((q) => q.id === id);
    if (i >= 0) queue.splice(i, 1);
    if (shown?.p.id === id) {
      shown.el.remove();
      shown = null;
      next();
    }
  };
  const next = () => {
    if (shown || !queue.length) return;
    const p = queue[0];
    const el = render(p, reply);
    document.body.append(el);
    el.querySelector<HTMLElement>('input, .btn.primary')?.focus();
    shown = { p, el };
  };

  await listen<Prompt>('ssh-prompt', (e) => {
    queue.push(e.payload);
    next();
  });
  await listen<number>('ssh-prompt-done', (e) => done(e.payload));
}

function title(p: Prompt): string {
  const t = p.prompt;
  if (p.kind === 'none' || /user presence|touch/i.test(t)) return 'Touch your security key';
  if (/\bPIN\b/i.test(t)) return 'Security key PIN';
  if (/passphrase/i.test(t)) return 'Key passphrase';
  if (/authenticity of host|host key/i.test(t)) return 'New host key';
  if (/password/i.test(t)) return 'Password';
  return 'ssh';
}

function render(p: Prompt, reply: (p: Prompt, answer: string | null) => void): HTMLElement {
  const head = h('div', { class: 'sshp-title' }, title(p));
  const text = h('pre', { class: 'sshp-text' }, p.prompt.trim());
  let body: HTMLElement;
  if (p.kind === 'none') {
    // ssh closes this itself once the key was touched
    body = h('div', { class: 'sshp-actions' },
      h('div', { class: 'sshp-wait' }, h('span', { class: 'sshp-pulse' }), 'Waiting for the key…'),
      // Cancel stops this connection attempt
      h('button', { class: 'btn', type: 'button', onclick: () => reply(p, null) }, 'Cancel'));
  } else if (p.kind === 'confirm' || /\(yes\/no/i.test(p.prompt)) {
    body = h('div', { class: 'sshp-actions' },
      h('button', { class: 'btn', onclick: () => reply(p, 'no') }, 'No'),
      h('button', { class: 'btn primary', onclick: () => reply(p, 'yes') }, 'Yes'));
  } else {
    const input = h('input', { type: 'password', class: 'sshp-input', autocomplete: 'off', spellcheck: 'false' });
    const form = h('form', { class: 'sshp-form' }, input,
      h('div', { class: 'sshp-actions' },
        h('button', { class: 'btn', type: 'button', onclick: () => reply(p, null) }, 'Cancel'),
        h('button', { class: 'btn primary', type: 'submit' }, 'OK')));
    form.onsubmit = (e) => {
      e.preventDefault();
      reply(p, input.value);
    };
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') reply(p, null);
    });
    body = form;
  }
  return h('div', { class: 'sshp-backdrop' }, h('div', { class: 'sshp', role: 'dialog' }, head, text, body));
}

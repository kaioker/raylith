import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import type { Rpc } from './rpc';
import { b64ToBytes, bytesToB64 } from './util';

export interface Shell {
  term: Terminal;
  /** Types a command into the shell and presses Enter (starting a shell if needed). */
  run(cmd: string): Promise<void>;
}

/** A real shell on the host (bash/zsh, or PowerShell on Windows) via the daemon's PTY. */
export async function startTerminal(rpc: Rpc, el: HTMLElement): Promise<Shell> {
  const term = new Terminal({
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace',
    fontSize: 13,
    cursorBlink: true,
    theme: { background: '#272727', foreground: '#e4e8eb', cursor: '#008782', cursorAccent: '#272727', selectionBackground: 'rgba(0, 135, 130, 0.45)' },
    scrollback: 5000,
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.open(el);
  fit.fit();

  let id = 0;
  const open = async () => {
    id = (await rpc.call<{ id: number }>('term.open', { cols: term.cols, rows: term.rows })).id;
  };
  rpc.on('term.data', (d) => {
    if (d.id === id) term.write(b64ToBytes(d.data));
  });
  rpc.on('term.exit', (d) => {
    if (d.id !== id) return;
    term.write('\r\n\x1b[2m[shell exited, press any key for a new one]\x1b[0m\r\n');
    id = 0;
  });

  const enc = new TextEncoder();
  term.onData((s) => {
    if (!id) {
      term.reset();
      open();
      return;
    }
    rpc.call('term.input', { id, data: bytesToB64(enc.encode(s)) }).catch(() => {});
  });

  new ResizeObserver(() => {
    if (el.offsetParent === null) return; // hidden
    fit.fit();
    if (id) rpc.call('term.resize', { id, cols: term.cols, rows: term.rows }).catch(() => {});
  }).observe(el);

  await open();
  return {
    term,
    run: async (cmd) => {
      if (!id) {
        term.reset();
        await open();
      }
      term.focus();
      await rpc.call('term.input', { id, data: bytesToB64(enc.encode(cmd + '\r')) });
    },
  };
}

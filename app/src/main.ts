import './styles.css';
import { AgentPane } from './agent';
import { Changes } from './changes';
import { chooseTarget } from './connect';
import { Editors } from './editor';
import { Rpc } from './rpc';
import { startTerminal } from './terminal';
import { Tree } from './tree';
import { debounce, h, splitter } from './util';

document.documentElement.dataset.theme = 'azule';
const app = document.getElementById('root')!;

async function main() {
  let rpc: Rpc;
  let target;
  for (;;) {
    target = await chooseTarget(app);
    try {
      rpc = await Rpc.connect(target.url, target.token);
      break;
    } catch (e) {
      alert(String(e));
    }
  }
  const info = await rpc.call<{ root: string; os: string; hostname: string }>('info');
  document.title = `${info.hostname}: ${info.root} · Raylith Editor`;

  // ---- layout ------------------------------------------------------------
  const filesTab = h('button', { class: 'side-tab active' }, 'Files');
  const changesTab = h('button', { class: 'side-tab' }, 'Changes');
  const treeEl = h('div', { class: 'side-body tree' });
  const changesEl = h('div', { class: 'side-body changes', hidden: true });
  const sidebar = h('aside', { class: 'sidebar nav-side' }, h('div', { class: 'side-tabs' }, filesTab, changesTab), treeEl, changesEl);

  const tabsEl = h('div', { class: 'tabs' });
  const editorEl = h('div', { class: 'editor' });
  const diffEl = h('div', { class: 'editor' });
  const editorBox = h('div', { class: 'editor-box' }, editorEl, diffEl);
  const termEl = h('div', { class: 'term-host' });
  const termBox = h('div', { class: 'terminal-box' }, h('div', { class: 'pane-header' }, h('span', { class: 'pane-title' }, 'Terminal')), termEl);
  const hSplit = h('div', { class: 'split-h' });
  const center = h('main', { class: 'center' }, tabsEl, editorBox, hSplit, termBox);

  const agentEl = h('section', { class: 'agent' });
  const v1 = h('div', { class: 'split-v' });
  const v2 = h('div', { class: 'split-v' });
  const shell = h('div', { class: 'shell' }, sidebar, v1, center, v2, agentEl);
  const lost = h('div', { class: 'lost', hidden: true }, h('div', {}, 'Connection lost.'), h('small', {}, 'Claude keeps working on the host. Reconnect to pick up where it is.'), h('button', { class: 'btn primary', onclick: () => location.reload() }, 'Reconnect'));
  const topbar = h(
    'header',
    { class: 'topbar nav-top' },
    h('div', { class: 'brand' }, h('span', { class: 'brand-mark' }), 'Raylith Editor'),
    h('span', { class: 'top-label', title: info.root }, `${info.hostname} · ${info.root}`),
    h('span', { class: 'spacer' }),
    h('span', { class: 'conn-dot' }, info.os),
  );
  app.replaceChildren(h('div', { class: 'app' }, topbar, shell), lost);

  // resizable panes
  const css = document.documentElement.style;
  let w0 = 0;
  splitter(v1, () => (w0 = sidebar.offsetWidth), (dx) => css.setProperty('--side-w', `${Math.max(140, w0 + dx)}px`));
  splitter(v2, () => (w0 = agentEl.offsetWidth), (dx) => css.setProperty('--agent-w', `${Math.max(280, w0 - dx)}px`));
  splitter(hSplit, () => (w0 = termBox.offsetHeight), (_dx, dy) => css.setProperty('--term-h', `${Math.max(60, w0 - dy)}px`));

  // ---- components --------------------------------------------------------
  const editors = new Editors(rpc, tabsEl, editorEl, diffEl);
  const tree = new Tree(rpc, treeEl, (p) => editors.open(p));
  const changes = new Changes(rpc, changesEl, (p) => editors.showDiff(p));
  changes.onCount = (n) => (changesTab.textContent = n ? `Changes (${n})` : 'Changes');

  const showSide = (which: 'files' | 'changes') => {
    filesTab.classList.toggle('active', which === 'files');
    changesTab.classList.toggle('active', which === 'changes');
    treeEl.hidden = which !== 'files';
    changesEl.hidden = which !== 'changes';
    if (which === 'changes') changes.refresh();
  };
  filesTab.onclick = () => showSide('files');
  changesTab.onclick = () => showSide('changes');

  const agent = new AgentPane(rpc, agentEl, {
    root: info.root,
    sessionKey: `raylith.session:${target.label}`,
    openFile: (p) => editors.open(p),
    showDiff: (p) => {
      showSide('changes');
      editors.showDiff(p);
    },
    onTurnEnd: () => changes.refresh(),
  });

  const refreshChanges = debounce(() => changes.refresh(), 400);
  rpc.on('fs.changed', ({ paths }: { paths: string[] }) => {
    tree.refresh(paths);
    editors.onDiskChange(paths);
    refreshChanges();
  });

  rpc.onClose = () => (lost.hidden = false);
  window.addEventListener('beforeunload', (e) => {
    if (editors.hasUnsaved()) e.preventDefault();
  });

  // keyboard: Ctrl/Cmd+L focuses Claude, Ctrl+` toggles the terminal
  window.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      agent.focus();
    } else if (e.ctrlKey && e.key === '`') {
      e.preventDefault();
      const hide = !termBox.hidden;
      termBox.hidden = hSplit.hidden = hide;
    }
  });

  startTerminal(rpc, termEl).catch((e) => termEl.append(h('div', { class: 'tree-error' }, `terminal: ${e}`)));
  agent.focus();
}

main();

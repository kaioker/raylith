import './styles.css';
import { AgentPane } from './agent';
import { Changes } from './changes';
import { chooseTarget } from './connect';
import { Editors } from './editor';
import { inspect } from './inspect';
import { Rpc } from './rpc';
import { installSshPrompts } from './sshprompt';
import { disconnectButton, installNewWindowShortcut, newWindowButton, setWindowTitle, windowControls } from './windows';
import { versionLabel } from './version';
import { type Shell, startTerminal } from './terminal';
import { ClaudeHost } from './claude';
import { StatusBar } from './statusbar';
import { GitHubCard } from './github';
import { History } from './history';
import { Tree } from './tree';
import { debounce, h, splitter } from './util';

document.documentElement.dataset.theme = 'azule';
// In the app on macOS the title bar is hidden and the top bar stands in for it.
if ('__TAURI_INTERNALS__' in window && /Mac/.test(navigator.platform)) document.documentElement.classList.add('mac-titlebar');
void installSshPrompts();
installNewWindowShortcut();
const app = document.getElementById('root')!;
const isTauri = '__TAURI_INTERNALS__' in window;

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
  let leaving = false; // disconnecting on purpose: no unsaved-changes prompt on reload
  // the window is named after the server: the ssh host as picked, or this machine's name
  void setWindowTitle(target.server || info.hostname.replace(/\.local$/, ''));

  // ---- layout ------------------------------------------------------------
  const filesTab = h('button', { class: 'side-tab active' }, 'Files');
  const changesTab = h('button', { class: 'side-tab' }, 'Changes');
  const treeEl = h('div', { class: 'side-body tree' });
  // Changes: GitHub, then uncommitted files, then the commit graph; a clicked commit's details pin to the bottom
  const changedHead = h('div', { class: 'git-head' }, 'Changes');
  const changesList = h('div');
  const historyList = h('div');
  const historyDetail = h('div', { class: 'git-detail' });
  const gitScroll = h('div', { class: 'git-scroll' });
  const changesEl = h('div', { class: 'side-body changes', hidden: true }, gitScroll, historyDetail);
  const sidebar = h('aside', { class: 'sidebar nav-side' }, h('div', { class: 'side-tabs' }, filesTab, changesTab), treeEl, changesEl);

  const tabsEl = h('div', { class: 'tabs' });
  const editorEl = h('div', { class: 'editor' });
  const diffEl = h('div', { class: 'editor' });
  const agentEl = h('section', { class: 'agent' });
  const editorBox = h('div', { class: 'editor-box' }, agentEl, editorEl, diffEl);
  const termEl = h('div', { class: 'term-host' });
  const termBox = h('div', { class: 'terminal-box' }, h('div', { class: 'pane-header' }, h('span', { class: 'pane-title' }, 'Terminal')), termEl);
  const hSplit = h('div', { class: 'split-h' });
  const center = h('main', { class: 'center' }, tabsEl, editorBox, hSplit, termBox);

  const v1 = h('div', { class: 'split-v' });
  const shell = h('div', { class: 'shell' }, sidebar, v1, center);
  const lost = h('div', { class: 'lost', hidden: true }, h('div', {}, 'Connection lost.'), h('small', {}, 'Claude keeps working on the host. Reconnect to pick up where it is.'), h('button', { class: 'btn primary', onclick: () => location.reload() }, 'Reconnect'));
  const topbar = h(
    'header',
    { class: 'topbar nav-top', 'data-tauri-drag-region': '' },
    h('div', { class: 'brand', 'data-tauri-drag-region': '' }, 'Raylith Editor', versionLabel()),
    h('span', { class: 'top-label', title: info.root, 'data-tauri-drag-region': '' }, `${info.hostname} · ${info.root}`),
    h('span', { class: 'spacer', 'data-tauri-drag-region': '' }),
    isTauri ? disconnectButton(() => editors.hasUnsaved(), () => (leaving = true)) : null,
    newWindowButton(),
    h('span', { class: 'conn-dot', 'data-tauri-drag-region': '' }, info.os),
    windowControls(),
  );
  const claude = new ClaudeHost(rpc);
  const statusbar = new StatusBar(rpc, claude, info.hostname, () => editors.showClaude());
  app.replaceChildren(h('div', { class: 'app' }, topbar, shell, statusbar.el), lost);

  // resizable panes
  const css = document.documentElement.style;
  let w0 = 0;
  splitter(v1, () => (w0 = sidebar.offsetWidth), (dx) => css.setProperty('--side-w', `${Math.max(140, w0 + dx)}px`));
  // dragging stops where the CSS max-height does, so the handle doesn't run ahead of the terminal
  splitter(hSplit, () => (w0 = termBox.offsetHeight), (_dx, dy) => css.setProperty('--term-h', `${Math.max(60, Math.min(center.clientHeight - 300, w0 - dy))}px`));

  const shellReady = startTerminal(rpc, termEl);
  shellReady.catch(() => {}); // reported below
  const runInTerminal = async (cmd: string) => {
    termBox.hidden = hSplit.hidden = false;
    const sh = await shellReady;
    await sh.run(cmd);
  };

  // ---- components --------------------------------------------------------
  const editors = new Editors(rpc, tabsEl, editorEl, diffEl, agentEl);
  const mention = (paths: string[]) => {
    editors.showClaude();
    agent.mention(paths);
  };
  const tree = new Tree(rpc, treeEl, {
    root: info.root,
    open: (p, focus) => editors.open(p, undefined, focus),
    inspect: (p) => inspect(rpc, p, { open: (q) => editors.open(q), mention }),
    mention,
    moved: (from, to) => editors.moved(from, to),
    error: (msg) => alert(msg),
  });
  const github = new GitHubCard(rpc, {
    hostName: info.hostname,
    runInTerminal: (cmd) => runInTerminal(cmd),
    published: () => {
      void changes.refresh();
      void history.refresh(true);
      void statusbar.refreshGit();
    },
  });
  const changes = new Changes(rpc, changesList, (p) => editors.showDiff(p));
  const history = new History(rpc, historyList, historyDetail, (p, parent, hash, old) => editors.showCommitDiff(p, parent, hash, old));
  gitScroll.append(github.el, changedHead, changesList, h('div', { class: 'git-head' }, 'History'), historyList);
  changes.onCount = (n) => {
    changesTab.textContent = n ? `Changes (${n})` : 'Changes';
    changedHead.textContent = n ? `Changes · ${n}` : 'Changes';
    statusbar.setChanges(n);
  };

  const showSide = (which: 'files' | 'changes') => {
    filesTab.classList.toggle('active', which === 'files');
    changesTab.classList.toggle('active', which === 'changes');
    treeEl.hidden = which !== 'files';
    changesEl.hidden = which !== 'changes';
    if (which === 'changes') {
      changes.refresh();
      void github.refresh();
      void history.refresh(true);
    }
  };
  filesTab.onclick = () => showSide('files');
  changesTab.onclick = () => showSide('changes');
  // commits, branch switches and pulls made outside Raylith show up when you come back
  window.addEventListener('focus', () => {
    if (!changesEl.hidden) void history.refresh(true);
  });

  const agent = new AgentPane(rpc, agentEl, {
    root: info.root,
    label: target.label,
    openFile: (p) => editors.open(p),
    showDiff: (p) => {
      showSide('changes');
      editors.showDiff(p);
    },
    onTurnEnd: () => {
      changes.refresh();
      void history.refresh();
      void statusbar.refreshGit();
    },
    editorContext: () => editors.context(),
    onEditorContext: (cb) => editors.onContext(cb),
    treeSelection: () => tree.selection(),
    onTreeSelection: (cb) => {
      const prev = tree.onSelection;
      tree.onSelection = () => (prev(), cb());
    },
    review: (r) => editors.review(r),
    closeReview: (id) => editors.closeReview(id),
    onState: (state) => editors.setClaudeState(state),
    claude,
    hostName: info.hostname,
    runInTerminal,
    onSummary: (s) => statusbar.setAgents(s),
  });
  void claude.start();
  editors.onShowClaude = () => agent.focus();
  editors.onNewClaude = () => agent.newConversation();
  // the connect screen's gear: open ~/.ssh/config (plain text) right away
  if (target.openFile) void editors.open(target.openFile);

  const refreshChanges = debounce(() => changes.refresh(), 400);
  rpc.on('fs.changed', ({ paths }: { paths: string[] }) => {
    tree.refresh(paths);
    editors.onDiskChange(paths);
    refreshChanges();
  });

  rpc.onClose = () => {
    lost.hidden = false;
    statusbar.setConnected(false);
  };
  window.addEventListener('beforeunload', (e) => {
    if (!leaving && editors.hasUnsaved()) e.preventDefault();
  });

  // keyboard: Ctrl/Cmd+L shows Claude, bringing along the tree's selection or
  // selected terminal output; Ctrl+` toggles the terminal
  let sh: Shell | null = null;
  window.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      const files = tree.hasFocus() ? tree.selection() : [];
      const term = sh?.term;
      const out = termEl.contains(document.activeElement) && term?.hasSelection() ? term.getSelection() : '';
      editors.showClaude();
      if (files.length) agent.mention(files);
      if (out.trim()) {
        agent.addSnippet('terminal output', out);
        term?.clearSelection();
      }
    } else if (e.ctrlKey && e.key === '`') {
      e.preventDefault();
      const hide = !termBox.hidden;
      termBox.hidden = hSplit.hidden = hide;
    }
  });

  shellReady.then((s) => (sh = s)).catch((e) => termEl.append(h('div', { class: 'tree-error' }, `terminal: ${e}`)));
  editors.showClaude(); // Claude is the tab you start on
}

main();

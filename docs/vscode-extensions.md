# Installed VS Code extensions: what they do, and how Raylith could copy them

This is a survey of the VS Code extensions installed in `~/.vscode/extensions/` (44 extensions; GitLens is installed twice, 19.7.0 and 19.8.0, and only 19.8.0 is covered). For each one it lists what the extension actually contributes (from its `package.json`: commands, views, languages, debuggers, custom editors, settings) and what its README says it does, then suggests how Raylith could offer the same thing.

Raylith today, for reference: a Tauri app (Monaco tabs with live reload, Monaco diff for git changes, xterm.js terminal, file tree, Claude chat pane) talking over one `ssh -L` tunnel to `raylithd` on the host. The daemon's RPC surface is small: `fs.list/read/write` + `fs.changed` events, `term.open/input/resize/close`, `git.status/original/revert`, and `agent.*` (headless `claude`). `fs.read` returns `{binary: true, size}` for binary files, so any image/PDF/zip viewer first needs a binary read RPC. Monaco's TypeScript service is deliberately limited to syntax checks. There is no LSP, search, debugger or extension system yet.

The "How to copy" column uses these buckets:

- **built-in UI**: a pane, view or command in the Tauri/TypeScript app, using RPCs that mostly exist.
- **daemon feature**: needs new RPCs in raylithd (Go), plus UI.
- **language server/tooling on host**: run an existing LSP server, debug adapter, formatter or kernel on the host, next to the code, and bridge it through raylithd.
- **Monaco feature/setting**: Monaco already has the API (providers, decorations, options); mostly front-end work.
- **not needed/Claude covers it**: niche for this workflow, or Claude already does the job.

## Summary table

| Extension | What it is | How Raylith could copy it | Effort |
|---|---|---|---|
| ms-vscode-remote.remote-ssh | Open a remote folder over SSH, run the VS Code server there | built-in UI (already the core of Raylith); add reconnect/survive-disconnect, port forwarding, add-host, kill-server, logs | M |
| ms-vscode-remote.remote-ssh-edit | Syntax colouring, keyword completion and snippets for `ssh_config` | Monaco feature: Monarch grammar + completion provider for ssh_config | S |
| ms-vscode.remote-explorer | Side bar list of SSH hosts/tunnels with recent folders per host | built-in UI: recent folders per host on the Connect screen; host switcher while connected | S |
| natizyskunk.sftp | Sync a local folder to a remote over SFTP/FTP, remote file browser | daemon feature: upload/download between Mac and host, diff against another host; rest not needed | M |
| sydeslyde.open-in-new-instance | Open a folder from the explorer in a new VS Code window | built-in UI: "Open in new window" in the tree (new Tauri window, same host, that path) | S |
| mrmlnc.vscode-duplicate | Duplicate a file or folder from the explorer | daemon feature: `fs.copy` (+ rename/delete/mkdir) and tree context menu | S |
| eamodio.gitlens | Blame, hovers, CodeLens, history, commit graph, worktrees, PRs, AI git helpers, agent session tracking | daemon feature (`git.blame/log/show/worktree`) + Monaco decorations; AI parts are Claude's job | L (blame alone S) |
| mhutchie.git-graph | Interactive commit graph with branch/tag/stash actions and commit compare | daemon feature (`git.log` with parents/refs) + built-in UI graph view reusing Monaco diff | M |
| bmewburn.vscode-intelephense-client | PHP language server: completion, go-to, references, diagnostics, formatting | language server on host: run `intelephense --stdio` through an LSP bridge | L for the bridge, S after |
| ms-python.vscode-pylance | Python language server (Pyright-based): completion, types, diagnostics, inlay hints | language server on host: pyright / basedpyright (Pylance itself is MS-only) via the LSP bridge | S after bridge |
| ms-vscode.cpptools | C/C++ IntelliSense, GDB/LLDB debugging, build tasks, clang-tidy | language server on host: clangd via LSP bridge; gdb/lldb-dap via DAP bridge | M after bridges |
| mathiasfrohlich.kotlin | Kotlin syntax highlighting and snippets | Monaco feature: Monaco already has Kotlin; add snippets; Kotlin LSP via bridge later | S |
| william-voyek.vscode-nginx | NGINX config syntax highlighting | Monaco feature: Monarch grammar (or load its TextMate grammar) | S |
| christian-kohler.path-intellisense | Completes file paths inside strings/imports | Monaco feature: completion provider backed by `fs.list` | S |
| zignd.html-css-class-completion | Completes CSS class names in `class=`/`className` from workspace CSS | daemon feature (class index or ripgrep) + Monaco completion; or HTML/CSS LSP | S-M |
| circlecodesolution.ccs-flutter-color | Inline colour swatches + picker for colour literals | Monaco feature: `DocumentColorProvider` with regexes | S |
| ms-python.debugpy | Python debug adapter (debugpy) | language server/tooling on host: `python -m debugpy.adapter` via a DAP bridge + debug UI | L for the bridge, S after |
| xdebug.php-debug | PHP debug adapter for Xdebug (DBGp) | tooling on host: run the adapter (or a Go DBGp client) inside raylithd via the DAP bridge | M after bridge |
| ms-python.python | Python core: interpreter picker, run file/selection, tests, REPL | built-in UI + daemon feature: interpreter detection, run in terminal, pytest test view | M |
| ms-python.vscode-python-envs | Python environments and packages view (venv/conda/pyenv/poetry/uv) | daemon feature: env detection + activated terminals; package ops mostly Claude | M |
| ms-python.isort | isort import sorting (as an LSP server) | language server/tooling on host: formatter/organize-imports runner (or ruff server) | S |
| ms-toolsai.jupyter | Notebook editor, kernels, interactive window, variables, export | tooling on host: Jupyter server/kernel on host + built-in notebook UI | L |
| ms-toolsai.jupyter-keymap | Jupyter command-mode keys for notebooks | built-in UI: part of the notebook view | S (once notebooks exist) |
| ms-toolsai.jupyter-renderers | Renderers for notebook outputs (images, Plotly, Vega, GeoJSON, HTML) | built-in UI: sandboxed iframe output renderers | M |
| ms-toolsai.vscode-jupyter-cell-tags | Edit notebook cell tags (papermill parameters etc.) | built-in UI: cell metadata editor | S |
| ms-toolsai.vscode-jupyter-slideshow | Set slide types on notebook cells for nbconvert | not needed/Claude covers it | S |
| shd101wyy.markdown-preview-enhanced | Markdown preview with math, diagrams, scroll sync, code chunks, export, wiki links | built-in UI: preview pane (markdown-it + KaTeX + Mermaid) | M |
| simonsiefke.svg-preview | Live SVG preview with pan/zoom | built-in UI: same preview pane | S |
| tomoki1207.pdf | PDF viewer (pdf.js) | built-in UI + daemon binary read: pdf.js in a tab | S-M |
| kisstkondoros.vscode-gutter-preview | Image thumbnails in the gutter and on hover for image paths | Monaco feature: hover provider + glyph decorations, images via binary read | S |
| ms-vscode.live-server | Local web server with embedded preview and auto-reload | daemon feature: static server on the host + port forwarding + preview tab | M |
| adamraichu.zip-viewer | Zip/gzip custom editor: browse, preview, extract, create | daemon feature: `archive.list/extract/create` + viewer tab | M |
| slevesque.vscode-zipexplorer | Tree view of a zip's contents, extract entries | daemon feature: same archive RPCs as above | S (with zip-viewer) |
| tyriar.luna-paint | Raster image editor (layers, tools) inside VS Code | not needed/Claude covers it (do an image viewer instead) | L (viewer S) |
| misodee.vscode-nbt | Minecraft NBT viewer with 3D structure view | not needed (future plugin) | L |
| mohsen1.prettify-json | One command to pretty-print JSON | Monaco feature: built-in JSON formatter already there; expose Format Document | S |
| numso.prettier-standard-vscode | JS formatter using prettier-standard | tooling on host: formatter runner (stdin to stdout) + format on save | S |
| rifi2k.format-html-in-php | Formats the HTML parts of PHP files with js-beautify | tooling on host: formatter runner, or Intelephense formatting | S |
| oderwat.indent-rainbow | Colours indentation levels, flags bad indentation | Monaco feature: line decorations per indent level | S |
| ms-vsliveshare.vsliveshare | Real-time co-editing, shared terminals/servers/debugging | daemon feature: several clients on one raylithd + presence/follow; true co-editing needs a CRDT | L |
| anthropic.claude-code | Claude Code agent panel in VS Code | built-in UI: Raylith's Claude pane; add inline diff review, @-mentions, sessions list, rewind, "Fix with Claude" | M |
| vscode-icons-team.vscode-icons | File/folder icon theme with per-name associations | built-in UI: icon set + mapping in the file tree (or load VS Code icon-theme JSON) | S-M |
| wayou.vscode-icons-mac | Same icon theme with classic mac folder icons | built-in UI: same as vscode-icons | S |
| ms-vscode.vscode-serial-monitor | Serial port monitor panel (baud, line endings, send file, logging) | built-in UI: run picocom/screen in a terminal on the host; a dedicated panel later via daemon | S (terminal) / M |

---

## 1. Remote & files

### ms-vscode-remote.remote-ssh (Remote - SSH 0.128.0)

**What it does**
- Opens any folder on an SSH host and runs a "VS Code Server" there, so extensions, terminals and language servers run remotely.
- Commands: Connect to Host..., Connect Current Window to Host..., New Window on Active Host, Open SSH Configuration File..., Add New SSH Host..., Kill VS Code Server on Host..., Uninstall VS Code Server from Host..., Kill Local Connection Server For Host..., Show Log, Open Web UI.
- Settings worth noting: `remote.SSH.defaultForwardedPorts` (ports forwarded on connect), `enableDynamicForwarding` (add new tunnels over the existing connection), `enableAgentForwarding`, `enableX11Forwarding`, `maxReconnectionAttempts` and `reconnectionGraceTime` (how long the remote server waits for a disconnected client before shutting down), `useLocalServer` (one shared SSH connection across windows and reloads), `serverInstallPath` (per-host install dir), `remotePlatform`, `preconnect` (local script to run before connecting), `showLoginTerminal` (interactive password / 2FA prompts), `connectTimeout`, `httpProxy`.
- Remote status-bar indicator with a quick menu; a remote-ssh chat participant.

**How it works**: the local "UI" extension runs the system `ssh`, uploads/downloads a server build into `~/.vscode-server` (or `serverInstallPath`), and forwards a port to it; there is a local connection server so windows can share a connection. Same shape as Raylith.

**What it does that Raylith doesn't yet**
- Survives disconnects: reconnects automatically and the remote server keeps running for a grace period, so terminals and tasks continue. Raylith's README says closing ssh stops the daemon. (The working tree has uncommitted `daemon/state.go` + `detach_*.go` with a `.raylith/daemon.json` record of a running daemon, which looks like this feature in progress.)
- Port forwarding: forwarded ports list, auto-forward when a process prints a localhost URL, dynamic forwarding.
- Password / keyboard-interactive login (Raylith forces `BatchMode=yes`), agent forwarding, X11.
- Add New SSH Host (writes a `Host` block), Open SSH config, kill/uninstall server on host, per-host logs.
- Several windows on the same host sharing one connection.

**Copying it into Raylith**
- Disconnect survival: let raylithd detach from the ssh session (setsid, write `daemon.json` with addr/token as already started), keep PTYs and the Claude process alive, buffer recent terminal output and agent events, and have the app re-attach on reconnect. Add an idle timeout (like `reconnectionGraceTime`) so abandoned daemons exit, except while `Busy`.
- Port forwarding: on demand, Tauri spawns `ssh -O forward` against a ControlMaster socket, or a second `ssh -L`; simplest is a raylithd TCP proxy multiplexed over the existing WebSocket (`port.open` RPC) so no extra ssh auth is needed. A "Ports" view listing listening ports (`ss -ltnp` / `lsof`) gives auto-detection.
- Password/2FA: run ssh in a PTY inside the app for the first connection with ControlMaster, then reuse the master. Hard part: handling prompts safely in the UI.
- Effort M overall; disconnect survival is the most valuable piece.

### ms-vscode-remote.remote-ssh-edit (Remote - SSH: Editing Configuration Files 0.87.0)

**What it does**: registers an `ssh_config` language with a TextMate grammar: syntax colouring, keyword completion and a few snippets when editing `~/.ssh/config` and included files.

**Copying it into Raylith**: Monaco has no ssh_config language. Register one with a small Monarch tokenizer (keywords like `Host`, `HostName`, `User`, `IdentityFile`, `ProxyJump`, `Include`) plus a completion provider listing the keywords. Useful because Raylith's Connect screen is driven by those files, so an "Edit SSH config" button that opens them locally (not on the host) fits. Effort S.

### ms-vscode.remote-explorer (Remote Explorer 0.5.0)

**What it does**
- "Remotes (Tunnels/SSH)" view listing SSH hosts from the config and Remote Tunnels, with recently opened folders under each host.
- Commands: Connect in New Window / Current Window, Open SSH Config File, New Remote, Refresh, Remove from Recent List, Unregister Tunnel; sign in with GitHub/Microsoft for tunnels.
- Settings: `remote-explorer.foldersSortOrder`, `collapseRecentFolders`.

**What it does that Raylith doesn't yet**: Raylith already lists hosts grouped by Include file (more than this extension does). Missing: recent folders per host for one-click reopen, a host list reachable while connected, and opening a second host in a new window.

**Copying it into Raylith**: store `{host, path, lastOpened}` in the app's local config and show recents under each host on the Connect screen; add "Open in new window" via Tauri multi-window. Effort S.

### natizyskunk.sftp (SFTP 1.16.4)

**What it does**
- Keeps a local folder in sync with a remote folder over SFTP or FTP(S), configured by `.vscode/sftp.json`: `uploadOnSave`, a `watcher` for files changed by build tools, `ignore` lists, multiple `profiles` (dev/prod) with `SFTP: Set Profile`, multiple contexts (sub-folders to different servers), and connection hopping through jump hosts.
- About 40 commands: Upload/Download File, Folder, Project, Changed Files (Ctrl+Alt+U), Force Upload/Download, Sync Local -> Remote / Remote -> Local / Both Directions, Diff with Remote, upload to all profiles, Delete, Create Folder/File, Open SSH in Terminal, Cancel All Transfers.
- "SFTP" activity-bar view: a remote file explorer with multi-select download/upload, `Edit in Local`, `View Content`.

**How it works**: pure Node SSH/FTP client libraries inside the extension; no server on the remote.

**What it does that Raylith doesn't yet**: Raylith edits in place on the host, so syncing is mostly irrelevant. The parts that still matter are: moving files between the Mac and the host (upload a local file, download a remote one), comparing a file against the same path on another host (e.g. staging vs production), and "deploy" to named targets.

**Copying it into Raylith**
- Upload/download: needs binary `fs.readBytes`/`fs.writeBytes` (chunked base64 over the WS) plus Tauri open/save dialogs and drag-and-drop onto the tree.
- Deploy targets: a per-project list of rsync targets run in a terminal on the host (`rsync -az --delete ./ prod:/var/www/...`), which uses the host's own SSH config and keys. Claude can run these too.
- Diff with another host: open a second read-only connection and feed both files to the Monaco diff editor. Effort M.

### sydeslyde.open-in-new-instance (Open in new Instance 1.2.1)

**What it does**: one command, "Open in new Instance", in the explorer context menu for folders (and files if `openInNewInstance.alsoShowForFiles`), opening that path in a new VS Code window.

**Copying it into Raylith**: a tree context-menu item that opens a new Tauri window connected to the same host with that folder as the project root (which installs/uses `<folder>/.raylith`). Consider reusing the existing daemon with a sub-root instead, to avoid a second install. Effort S.

### mrmlnc.vscode-duplicate (Duplicate action 1.2.1)

**What it does**: "Duplicate file or directory" from the explorer or editor tab context menu; prompts for the new path; `!!ext` / `&&ext` suffixes control whether the extension is kept. Settings `duplicate.openFileAfterCopy`, `duplicate.keepOriginalExtension`.

**Copying it into Raylith**: add `fs.copy`, `fs.rename`, `fs.delete` (to a trash folder), `fs.mkdir` RPCs and a tree context menu (New File, New Folder, Rename, Duplicate, Delete, Copy Path). Watch events already refresh the tree. Effort S.

---

## 2. Git

### eamodio.gitlens (GitLens 19.8.0)

**What it does** (1,200+ commands, 470+ settings; the main features)
- Blame: current-line blame at the end of the line (`gitlens.currentLine.*`), status-bar blame, rich hovers with commit details and linked PRs/issues, whole-file blame annotations, recent-changes and heatmap annotations (`gitlens.blame.*`, `gitlens.heatmap.*`).
- Git CodeLens: recent change and authors above files and symbols (`gitlens.codeLens.*`).
- Revision navigation: step a file backward/forward through history (`diffWithPrevious`, `diffWithNext`, `diffWithWorking`, Alt+, / Alt+.).
- Views (Source Control and GitLens containers): Commits, Branches, Remotes, Stashes, Tags, Worktrees, Contributors, Repositories, Search & Compare, Inspect, Line History, File History, Visual File History, Pull Request, Launchpad, Cloud Patches, Cloud Workspaces.
- Commit Graph (webview panel): rows with ahead/behind, per-worktree uncommitted rows, act from a row (branch, merge, rebase, cherry-pick, revert, stash, push, pull, open PR), Git-aware search (`message:`, `author:`, `file:`, `change:`).
- Interactive Rebase Editor: custom editor for `git-rebase-todo` with drag to reorder, squash/reword/drop, predicted conflicts.
- Worktrees: create from branch/commit/PR, open in a new window, move changes between worktrees.
- Agents: shows Claude Code sessions in the graph with live state (working, idle, needs input), resume a session from its row, an "Agent Kanban" board, terminal links for SHAs/branches, and a GitKraken MCP server for agents. Install hooks into AI agents.
- PRs and integrations: Launchpad triage, in-graph review/merge, stacked PRs, autolinks for GitHub/GitLab/Jira/Bitbucket/Azure DevOps.
- AI (Pro): Explain commit/branch/working changes, Generate Commit Message, Generate Changelog, Compose/Recompose Commits, Review Changes, AI auto-rebase.
- Git Command Palette (Alt+/): guided step-by-step git commands.

**How it works**: shells out to the `git` CLI (runs on the remote in Remote-SSH), webviews for the graph, rebase editor and visualisations, and VS Code decoration/CodeLens/hover APIs for the editor parts. The Pro parts call GitKraken's cloud.

**Copying it into Raylith**
- Blame (biggest value for the least work): `git.blame` RPC running `git blame --porcelain --incremental` (or `-L` ranges for the visible region); in Monaco, `deltaDecorations` with `after` content for the current line, a hover provider for details, and an optional gutter heatmap. Mark uncommitted lines (often Claude's) distinctly.
- File/line history: `git.log` (`--follow -- path`, `-L start,end:path`) and `git.show rev:path`, shown as a list that opens Monaco diffs. Reuses the existing diff view.
- Worktrees: `git.worktree.list/add/remove` and "start a Claude session in a new worktree", which lets several agents work in parallel without touching the same files. That ties naturally to Raylith's agent focus.
- Agent status per session is already in Raylith's own `agent.status`; a sessions list with working/idle/needs-input is the analogue of GitLens's agent rows.
- The AI features (explain, commit message, changelog, compose) are things Claude in the chat pane already does; add buttons that send canned prompts with the diff attached instead of re-implementing.
- Interactive rebase editor and PR integrations: later, if ever.
- Effort: blame S, history M, full graph/worktrees L.

### mhutchie.git-graph (Git Graph 1.30.0)

**What it does**
- "View Git Graph (git log)" opens a graph of local and remote branches, tags, stashes and uncommitted changes.
- Right-click actions: create/checkout/delete/fetch/merge/pull/push/rebase/rename/reset branches; add/delete/push tags; checkout, cherry-pick, drop, merge, revert commits; clean/reset/stash uncommitted changes; apply/pop/drop stashes; copy hashes and names.
- Commit Details View (click a commit): changed files as list or tree, click for a diff, open the current file. Ctrl/Cmd-click a second commit for a comparison view.
- Code Review mode: tracks which files you have looked at in a commit or comparison, persisted for 90 days.
- Branch filter dropdown (incl. `git-graph.customBranchGlobPatterns`), find widget, repository settings (remotes, issue linking, PR creation for GitHub/GitLab/Bitbucket), keyboard shortcuts, emoji shortcodes.
- About 110 settings for graph style/colours, dialogs' defaults, date format, columns, loading behaviour.

**How it works**: a webview; the extension host runs `git` commands and sends the data over.

**Copying it into Raylith**: a daemon `git.log` returning `{hash, parents, refs, author, date, subject}` pages (`git log --all --date-order --format=... --decorate=full`), plus `git.show --name-status` for commit details. The UI lays out lanes (a straightforward lane-assignment pass) on a canvas or SVG, and clicking a file opens the existing Monaco diff with `git show rev:path` contents. Actions are thin wrappers over git commands; route destructive ones (reset, force push) through a confirmation. The "reviewed files" tracking is a good fit for reviewing what Claude did across several commits. Effort M.

---

## 3. Languages & intellisense

The extensions in this section are best served by one shared building block: an **LSP bridge in raylithd**. The daemon spawns a language server on the host (`intelephense --stdio`, `pyright-langserver --stdio`, `clangd`, `kotlin-lsp`, `vscode-html-language-server`, ...), relays JSON-RPC messages over the existing WebSocket (`lsp.start {lang}` → id, `lsp.send`, `lsp.message` events), and the front end connects Monaco to it with `monaco-languageclient` or a hand-written mapping of the core requests (completion, hover, definition, references, rename, formatting, code actions, diagnostics). Because the server runs on the same machine as the files, `file://` URIs are the real host paths and no path mapping is needed. The hard parts: document sync (Monaco models → `didOpen/didChange`; files changed on disk by Claude → `didChangeWatchedFiles` from the existing fsnotify watcher), per-language server config/initialization options, installing servers on hosts that lack them (Node, or static binaries like clangd), memory on small hosts, and restart/crash handling. Diagnostics from the bridge also feed a Problems list and a "Fix with Claude" action.

### bmewburn.vscode-intelephense-client (PHP Intelephense 1.18.5)

**What it does**
- Free: fast completion with automatic `use` declarations, signature help, go to definition, find references, workspace and document symbols (outline, breadcrumbs), diagnostics from static analysis (undefined symbols/variables/methods, argument count, type errors, deprecated, unused...), PSR-12 formatting that also handles mixed HTML/PHP/JS/CSS, embedded HTML/JS/CSS intelligence, hover with PHP doc links, highlight, PHPStorm metadata, inline values for Xdebug.
- Premium (licence key): rename (incl. files), folding, find implementations, go to type definition/declaration, auto PHPDoc, smart select, code actions (import, implement abstract methods), type hierarchy, CodeLens (references, implementations, overrides), inlay hints, document links, `@mixin`.
- Commands: Index workspace, Cancel indexing, Enter licence key. About 75 settings: `intelephense.environment.phpVersion`, `includePaths`, `documentRoot`, `files.exclude`, `stubs`, all the `diagnostics.*` switches, `format.braces`, `phpdoc.*` templates, `codeLens.*`, `maxMemory`, `runtime`.

**How it works**: the VS Code extension is an open-source LSP client; the server (`intelephense` npm package, bundled in `node_modules/intelephense`) is proprietary but runs under plain Node with `--stdio`. Licence keys activate over HTTPS.

**Copying it into Raylith**: the first language to wire through the LSP bridge if PHP projects are common on these hosts: install `intelephense` with npm into `<project>/.raylith/lsp/` (or use a global one), start it with `--stdio`, pass `initializationOptions` (`storagePath`, `licenceKey`) and the `intelephense.*` settings via `workspace/configuration`. Requires Node on the host. Store the licence key locally in the app (not on the host, not in the repo). Effort S once the bridge exists.

### ms-python.vscode-pylance (Pylance 2026.4.1)

**What it does**
- Python language support built on Pyright: completion with auto-imports, signature help, hover/docstrings, go to definition, references, rename, outline, semantic highlighting, inlay hints (variable types, return types, call argument names, pytest parameters), code actions (add/remove imports, fix all), type checking modes `off/basic/standard/strict` (`python.analysis.typeCheckingMode`), `diagnosticMode` openFilesOnly/workspace, `languageServerMode` light/default/full.
- Commands: Restart, Clear persisted indices, Fold/Unfold All Docstrings, Toggle Block Comment, Install Matching Type Stubs, Generate Dependency File, profiling/logging.
- About 100 `python.analysis.*` settings (extraPaths, stubPath, include/exclude, diagnosticSeverityOverrides, autoImportCompletions, indexing...). Also contributes an MCP server and chat skills for Copilot.

**How it works**: bundled Node server (`dist/server.bundle.js`, `pyright.bundle.js`, bundled typeshed). Its licence restricts it to Microsoft's VS Code builds.

**Copying it into Raylith**: use open-source Pyright (`pyright-langserver --stdio`) or basedpyright (pip-installable, no Node needed) through the LSP bridge; both read `pyrightconfig.json` / `[tool.pyright]` so project config carries over. `ruff server` adds fast linting, formatting and organize-imports. Point the server at the selected interpreter/venv (see the Python section). Effort S after the bridge.

### ms-vscode.cpptools (C/C++ 1.35.6)

**What it does**
- IntelliSense (completion, hover with type size/alignment, go to, references, rename, inactive `#if` region dimming, semantic colouring, inlay hints) driven by `c_cpp_properties.json` / `compile_commands.json` (`C_Cpp.default.*`); Switch Header/Source (Alt+O), Create Declaration/Definition, Generate Doxygen comment, Run Code Analysis (clang-tidy) on file/open files/workspace.
- Debugging: `cppdbg` (GDB/LLDB via MI) and `cppvsdbg` (Windows); "Debug C/C++ File", "Run C/C++ File", Add Debug Configuration; SSH targets view for remote debugging.
- `cppbuild` task type, gcc problem matchers, compiler detection, vcpkg help; about 170 settings incl. VC-style formatting options.

**How it works**: native proprietary binaries (`bin/cpptools`, `cpptools-srv`) plus `debugAdapters/lldb-mi`; licensed only for Microsoft products.

**Copying it into Raylith**: use `clangd` on the host via the LSP bridge (static binaries exist for Linux/macOS; it reads `compile_commands.json`, does clang-tidy diagnostics, header/source switching via `textDocument/switchSourceHeader`). Debugging via the DAP bridge with `gdb -i dap` (GDB 14+) or `lldb-dap`. Effort M after both bridges.

### mathiasfrohlich.kotlin (Kotlin Language 1.7.1)

**What it does**: `kotlin` (`.kt`) and `kotlinscript` (`.kts`) languages, TextMate grammars (incl. Markdown code blocks), snippets, region folding. No intellisense.

**Copying it into Raylith**: Monaco ships a Kotlin Monarch tokenizer already, so highlighting likely works today; add snippets via a completion provider (`insertTextRules: InsertAsSnippet`). For real intellisense, JetBrains' `kotlin-lsp` or `kotlin-language-server` through the LSP bridge (heavy JVM processes; fine on a big host). Effort S.

### william-voyek.vscode-nginx (NGINX Configuration 0.7.2)

**What it does**: `nginx` language for `nginx.conf`, `*.conf`, `*.nginx` with a TextMate grammar. No settings.

**Copying it into Raylith**: Monaco has no nginx language. Either write a short Monarch tokenizer (directives, blocks, variables `$x`, strings, comments) or add TextMate grammar support (`vscode-textmate` + `vscode-oniguruma` WASM) so grammars like this one, ssh_config and Jinja can be loaded as-is (check each grammar's licence; this one is MIT). TextMate support is a one-time M that unlocks many small languages; a single Monarch grammar is S.

### christian-kohler.path-intellisense (Path Intellisense 2.10.0)

**What it does**: completes file and folder names while typing paths in strings and import statements. Honours tsconfig `baseUrl` and `paths`; settings `path-intellisense.mappings` (e.g. `"/": "${workspaceFolder}"`), `extensionOnImport`, `showHiddenFiles`, `autoSlashAfterDirectory`, `autoTriggerNextSuggestion`, `absolutePathToWorkspace`.

**Copying it into Raylith**: a Monaco completion provider registered for all languages, triggered on `/`, `.` and quotes; parse the string up to the cursor, resolve it relative to the file (or mappings), and call the existing `fs.list`. Cache directory listings and invalidate on `fs.changed`. Effort S.

### zignd.html-css-class-completion (IntelliSense for CSS class names in HTML 1.20.0)

**What it does**: scans workspace CSS (and stylesheets linked from HTML) for class selectors and completes them inside `class=""` in HTML, PHP, Blade, Twig, Razor, Vue, ERB, Handlebars, EJS, Django templates, and `className`/`class` in JS/JSX/TSX; `@apply` in CSS/SCSS for Tailwind; optional Emmet `.` trigger. Command "Cache CSS class definitions" (also a status-bar lightning icon). Settings: `includeGlobPattern`, `excludeGlobPattern`, `HTMLLanguages`, `CSSLanguages`, `JavaScriptLanguages`, `enableEmmetSupport`.

**Copying it into Raylith**: a daemon `css.classes` RPC that walks `**/*.{css,scss}` (respecting .gitignore) with a regex for `\.[A-Za-z_-][\w-]*` selectors, cached and refreshed by fsnotify; a Monaco completion provider active inside class attributes. Alternatively, `vscode-css-languageserver`/Tailwind's language server via the LSP bridge. Once ripgrep search exists, it can back this too. Effort S-M.

### circlecodesolution.ccs-flutter-color (Flutter Color 2.3.1)

**What it does**: shows a colour swatch next to colour literals (Flutter `Color(0xFF123456)`, `Color.fromARGB`, hex strings, RGB, also in JSON and other languages) and lets you change it with a picker. Settings `flutterColor.hexFormat` (upper/lower case), `includeAlpha`, `enableRgbSupport`, `rgbSpacing`.

**Copying it into Raylith**: Monaco's `colorDecorators` option plus `languages.registerColorProvider('*', ...)`: `provideDocumentColors` finds literals by regex and `provideColorPresentations` writes the picked colour back in the same format. CSS/HTML already get this from Monaco's CSS worker. Effort S.

---

## 4. Debugging

The shared building block here is a **DAP bridge in raylithd**: the daemon launches a Debug Adapter Protocol adapter on the host (`python -m debugpy.adapter`, the PHP Xdebug adapter, `gdb -i dap`, `lldb-dap`), relays DAP messages over the WebSocket, and the app provides the debug UI: breakpoints in Monaco's glyph margin (with conditions, hit counts, logpoints), a Run and Debug view (configurations from `.vscode/launch.json`, which Raylith can read directly since it's in the project), call stack, variables tree, watch, debug console (REPL), step controls and an inline current-line highlight. The adapter runs where the code runs, so there is no path mapping or reverse tunnel. The UI is the large part (L); each extra adapter is then S. Claude can also read a paused stack via a tool later, which is a Raylith-specific bonus.

### ms-python.debugpy (Python Debugger 2026.6.0)

**What it does**
- `debugpy` debug type: launch scripts/modules, attach to processes or remote `debugpy --listen` servers, Django/Flask/FastAPI configurations, breakpoints, stepping, variables, watch, debug console, inline values (`debugpy.showPythonInlineValues`), `debugpy.debugJustMyCode`, debug visualizers.
- Commands: Debug Python File, Debug using launch.json, Show Output, Clear Cache and Reload.

**How it works**: bundles the `debugpy` Python package (`bundled/libs/debugpy`) and launches its adapter with the selected interpreter.

**Copying it into Raylith**: via the DAP bridge, spawn `<venv>/bin/python -m debugpy.adapter` (install `debugpy` into `.raylith/py` with pip if missing, or vendor the wheel in the raylithd install). Add a "Debug this file" button on Python tabs that builds a launch config on the fly. Effort S after the bridge.

### xdebug.php-debug (PHP Debug 1.40.2)

**What it does**
- `php` debug type that listens for Xdebug (port 9003 by default): "Listen for Xdebug", "Launch currently open script" (CLI), "Launch Built-in web server".
- Line, conditional, hit-count, function breakpoints; break on exceptions/errors/warnings; multiple parallel requests; stack, scopes, superglobals; set variables; watches; debug console; run without debugging; DBGp proxy registration; Xdebug Cloud; Xdebug control sockets (pause a running process).
- launch.json options: `pathMappings`, `ignore`, `ignoreExceptions`, `skipFiles`, `skipEntryPaths`, `maxConnections`, `xdebugSettings` (max_children, max_depth...), `program`, `runtimeExecutable`, `env`/`envFile`.
- Commands: Debug PHP File, Run PHP File, Pause PHP process, Copy Value as var_export / json_encode / raw. Settings `php.debug.executablePath`, `php.debug.ideKey`.

**How it works**: a Node debug adapter (`out/dbgp.js`, `breakpoints.js`, `paths.js`...) that accepts Xdebug's DBGp TCP connections and translates them to DAP.

**Copying it into Raylith**: Raylith has an advantage over a local VS Code here: Xdebug connects to `localhost:9003` on the host, which is exactly where raylithd runs, so no `ssh -R` reverse tunnel and no `pathMappings` are needed. Two routes: run this MIT-licensed adapter under Node on the host via the DAP bridge, or implement the DBGp side directly in Go inside raylithd (DBGp is a small XML-over-TCP protocol) and expose it as DAP. Inline values could come from Intelephense. Effort M after the bridge.

(C/C++ debugging is covered under cpptools above. Live Share's two debuggers are covered under Live Share.)

---

## 5. Notebooks / Python

### ms-python.python (Python 2026.14.0)

**What it does**
- Hub extension that installs Pylance, Python Debugger and Python Environments (`extensionPack`).
- Interpreter selection (status bar; `python.defaultInterpreterPath`, `python.venvPath`, `python.envFile`), Create Environment, Create Terminal with activation (`python.terminal.activateEnvironment`).
- Run Python File (in terminal / dedicated terminal), Run Selection/Line in Python Terminal or Native REPL (Shift+Enter), Run in Django shell, Start REPL.
- Testing: pytest and unittest discovery and run in the Test Explorer (`python.testing.*`), rerun failed tests, copy test id, debug tests.
- Languages: pip-requirements, Jinja (`.j2`), plus yaml/toml/ini/json associations; problem matcher; six language-model tools for Copilot (environment details, install packages, create venv).

**How it works**: Node extension with helper Python scripts (`python_files/`: `interpreterInfo.py`, `normalizeSelection.py`, `vscode_pytest`, `unittestadapter`, test launchers, a jedi LSP fallback).

**Copying it into Raylith**
- Interpreter: daemon `py.interpreters` finds `.venv`, `venv`, `env/`, Poetry/conda envs and `python3` on PATH; the choice is stored in `.raylith/` and used for LSP, debug and new terminals (prepend `bin/` to PATH and set `VIRTUAL_ENV` when opening a PTY).
- Run file / send selection: a Run button that types `python file.py` into a terminal, and Shift+Enter that sends the selection to an `ipython`/`python` terminal (bracketed paste). This is mostly UI, since `term.input` already exists.
- Tests: a Testing view that runs `pytest --collect-only -q` to list tests and `pytest --junitxml=` to collect results, with gutter run icons per test; failures get "Fix with Claude".
- Effort M.

### ms-python.vscode-python-envs (Python Environments 1.46.0)

**What it does**
- "Python" activity-bar container with "Python Projects" (each project/folder and its selected env) and "Environment Managers" (venv, system, conda, pyenv, poetry, pipenv, uv) views.
- Create (quick or custom) and delete environments, set the project environment, manage packages (install, uninstall, change version) with pip, uv or conda, create activated terminals, activate/deactivate in the current terminal, run as task (`python` task type), PEP 723 inline-script environments, new project from template.
- Settings: `python-envs.defaultEnvManager`, `defaultPackageManager`, `alwaysUseUv`, `pythonProjects`, `terminal.autoActivationType`, search paths.

**How it works**: Node extension plus a native helper, the Python Environment Tool (PET), that discovers environments fast.

**Copying it into Raylith**: the detection half belongs in raylithd (same as the interpreter picker above; Go can do the filesystem scan quickly). Package management is a good thing to leave to Claude or the terminal ("add requests to this project" → Claude runs `uv add requests`); a read-only "installed packages" list (`pip list --format=json`) is cheap if wanted. Effort M for detection + activated terminals.

### ms-python.isort (isort 2026.8.0)

**What it does**: sorts Python imports with isort (bundled 9.0.1); registers as the "Organize Imports" provider (Shift+Alt+O, quick fix, `editor.codeActionsOnSave: source.organizeImports`), optional `isort --check` diagnostics (`isort.check`, `isort.severity`), `isort.args` (e.g. `--profile black`), `isort.path`/`interpreter`/`importStrategy` to use your own isort. Command: Restart Server.

**How it works**: a small Python LSP server (`bundled/tool/lsp_server.py` using pygls) that runs isort in-process.

**Copying it into Raylith**: a generic **formatter runner** in raylithd: `fmt.run {path, content, tool}` pipes the buffer to a configured command on the host (`isort -`, `ruff format -`, `ruff check --select I --fix -`, `black -`, `prettier --stdin-filepath`, `gofmt`, `php-cs-fixer`) and returns the result, applied as one Monaco edit (keeps undo). Config: language → list of commands, run on save optionally. Or run `ruff server` through the LSP bridge for organize-imports as a code action. Effort S.

### ms-toolsai.jupyter (Jupyter 2025.9.1)

**What it does**
- Notebook editing for `.ipynb` on VS Code's notebook UI: kernels from any Python environment, Jupyter servers (local or remote URL), and other-language kernels (Julia, R, C#).
- Run cell / run all / run above/below, interrupt/restart kernel, Run by Line and Debug Cell (kernel debug adapters), variables view ("Jupyter Variables") and data viewer for DataFrames, IPyWidgets renderer, export to Python script / HTML / PDF, import notebook to script.
- Interactive Window: `# %%` cells in `.py` files with CodeLens Run Cell, Shift+Enter to run selection, Run Current File in Interactive Window.
- About 24 keybindings (Ctrl+; chords for cell ops), about 54 settings (`jupyter.interactiveWindow.*`, `jupyter.kernels.*`, `notebookFileRoot`, `runStartupCommands`, `themeMatplotlibPlots`, `debugJustMyCode`...), six Copilot tools (configure notebook, list/install packages, restart kernel).

**How it works**: Node extension that starts/attaches to Jupyter kernels (ZeroMQ via a bundled kernel connection layer, or a Jupyter server's REST + WebSocket API), outputs rendered in webviews by renderer extensions.

**Copying it into Raylith**
- Step 1 (S-M): read-only `.ipynb` viewer (cells as read-only Monaco blocks, stored outputs rendered with the renderers below), since Claude already edits notebooks.
- Step 2 (M): `# %%` cells in `.py` files: CodeLens "Run cell" that sends the cell to an `ipython` terminal. Cheap and covers a lot.
- Step 3 (L): a real notebook editor. raylithd starts `jupyter server --no-browser --ip 127.0.0.1` (or `jupyter kernel`) in the chosen env and proxies its REST/WebSocket API over the Raylith WebSocket; the UI implements cells (one Monaco editor each), execution counts, outputs, kernel picker, interrupt/restart. Kernels keep running if the daemon survives disconnects, which is a strong argument for that feature.

### ms-toolsai.jupyter-keymap (Jupyter Keymap 1.1.2)

**What it does**: Jupyter's command-mode keys on notebook cells: A/B insert above/below, D D delete, C/X/V copy/cut/paste cells, Z undo, S save, J/K move, O toggle output, L / Shift+L line numbers, F find, Ctrl+Shift+- split cell, Ctrl+Enter / Shift+Enter run.

**Copying it into Raylith**: part of the notebook view (step 3 above): a command mode vs edit mode state and a keymap table. Effort S once notebooks exist.

### ms-toolsai.jupyter-renderers (Jupyter Notebook Renderers 1.3.0)

**What it does**: renders notebook output MIME types: images (png, jpeg, gif, webp, svg), Plotly, Vega and Vega-Lite (v2 to v5), GeoJSON maps, VDOM, data-resource tables, HTML/JavaScript outputs, and Markdown styles.

**Copying it into Raylith**: render each output in a sandboxed `<iframe sandbox="allow-scripts">` (no access to the app or the token), with Plotly and Vega bundles loaded lazily. The same iframe sandbox is what the Markdown/HTML preview needs, so build it once. Effort M.

### ms-toolsai.vscode-jupyter-cell-tags (Jupyter Cell Tags 0.1.9)

**What it does**: add/remove cell tags (for papermill, nbconvert, nbgrader), "Mark Cell as Parameters", a "Cell Tags" view, "Edit Cell Tags (JSON)".

**Copying it into Raylith**: a small metadata chip row on each notebook cell. Effort S after notebooks; low priority.

### ms-toolsai.vscode-jupyter-slideshow (Jupyter Slide Show 0.1.6)

**What it does**: sets each cell's slide type (slide, sub-slide, fragment, skip, notes) for `jupyter nbconvert --to slides`; "Switch Slide Type", "Edit Slide Type (JSON)".

**Copying it into Raylith**: not needed; it's notebook metadata Claude can set when asked. Effort S if ever.

---

## 6. Previews & viewers

Shared building blocks for this section: (1) a **binary read RPC** (`fs.readBytes`, chunked base64, with a size cap) since `fs.read` refuses binary files; (2) a **preview pane / custom viewer tab** in the app that picks a viewer by file type (image, SVG, PDF, Markdown, HTML, zip) and renders untrusted content in a sandboxed iframe; (3) for web apps, **port forwarding** from the host.

### shd101wyy.markdown-preview-enhanced (Markdown Preview Enhanced 0.8.42)

**What it does**
- Preview to the side (Ctrl+K V), in place, locked preview, or in a side panel; scroll sync both ways, click-preview-to-reveal-source, live update with debounce, zoom.
- Rendering: KaTeX/MathJax math, Mermaid, PlantUML, Graphviz, Vega, WaveDrom, D2, TikZ, front matter, emoji, extended tables, CriticMarkup, wiki links with backlinks, tags and a graph view (Open Graph View), TOC creation, themes and custom CSS.
- Code chunks: run code blocks in the document (Run Code Chunk, Shift+Enter; Run All).
- Export: HTML, PDF/PNG/JPEG via Chrome (puppeteer), Pandoc, eBook; presentations with reveal.js (Insert New Slide); image helper and uploaders; a "crossnote" server to build a standalone wiki; AI translation of the preview.
- Commands (43) and settings (87), e.g. `mathRenderingOption`, `mermaidTheme`, `previewTheme`, `enableScriptExecution`, `chromePath`, `pandocPath`.

**How it works**: the `crossnote` library renders Markdown to HTML in the extension host; a webview shows it; diagrams render locally or through configured servers; code chunks and export shell out to local tools.

**Copying it into Raylith**: a Markdown preview tab using markdown-it (with `data-line` attributes for scroll sync), KaTeX, highlight.js/Shiki, and Mermaid, rendered in the sandboxed iframe; relative images are fetched with `fs.readBytes` and turned into blob URLs. Live update from the Monaco model, and from `fs.changed` when Claude edits the file. Skip code chunks and export (Claude or pandoc in the terminal covers them). Markdown preview is valuable because Claude writes a lot of Markdown (plans, docs). Effort M.

### simonsiefke.svg-preview (Svg Preview 2.8.3)

**What it does**: live preview of SVG files and SVG inside other files, pan and zoom (up to 32767%). Commands Open Preview / Open Preview to the Side (Ctrl+Alt+P) / Reload; settings `svgPreview.autoOpen`, `scaleToFit`, `style` (e.g. background or checkerboard).

**Copying it into Raylith**: in the preview pane, render the current model's text as an `<img src="blob:...svg">` (no script execution) with CSS transform pan/zoom and a checkerboard background toggle; update on edit. Effort S.

### tomoki1207.pdf (vscode-pdf 1.2.2)

**What it does**: a custom editor for `*.pdf` using PDF.js. Settings `pdf-preview.default.cursor`, `scale`, `sidebar`, `scrollMode`, `spreadMode`.

**Copying it into Raylith**: PDF.js (Apache-2.0) in a viewer tab, fed by `fs.readBytes`. WKWebView can also display PDFs natively from a blob URL, which may be enough. Effort S-M (mostly the binary read).

### kisstkondoros.vscode-gutter-preview (Image preview 0.32.2)

**What it does**: shows a thumbnail in the gutter and on hover for image references in code (relative and absolute paths, URLs, data URIs, Markdown/AsciiDoc/LaTeX image syntax, CSS `url()`), with file size and "Reveal in Side Bar"/"Open Containing Folder" links. Supports png, jpg, gif, svg, webp, ico, avif, jfif. Settings: `gutterpreview.sourceFolders`, `paths` (aliases), `imagePreviewMaxHeight`/`MaxWidth`, `showImagePreviewOnGutter`, `showUnderline`, `currentColorForSVG`, `enableReferenceLookup`, `urlDetectionPatterns`.

**How it works**: a small language server finds image references; decorations and hover markdown show the image.

**Copying it into Raylith**: a Monaco hover provider that regex-matches image paths on the hovered line, fetches bytes via `fs.readBytes` (cached), and returns Markdown with a `data:` image; optional `glyphMarginClassName` decorations with a CSS background thumbnail. Effort S once binary reads exist.

### ms-vscode.live-server (Live Preview 0.4.20)

**What it does**
- Hosts a local web server for the workspace and previews HTML in an embedded browser (history, URL bar, find, DevTools) or an external browser; live refresh on edit or save (`livePreview.autoRefreshPreview`); pages can opt out with a `data-server-no-reload` attribute.
- Persistent server task with traffic logging (`Live Preview` task type), external-browser debugging via js-debug, embedded preview console output channel, multi-root (one server per root), previews of files outside the workspace.
- Commands: Start/Stop Server, Show Preview (internal/external/debug), Start Server Logging. Settings: `portNumber`, `serverRoot`, `defaultPreviewPath`, `hostIP`, `httpHeaders`, `previewDebounceDelay`, `openPreviewTarget`.

**How it works**: a Node HTTP server inside the extension that injects a reload script into HTML; a webview with an iframe as the "browser".

**Copying it into Raylith**: two pieces. (1) A static server in raylithd (`http.FileServer` on 127.0.0.1, injecting a small reload script into HTML responses and pushing reloads on `fs.changed`). (2) Port forwarding so the app (or the Mac's browser) can reach it, and any other dev server on the host (`npm run dev`, PHP's built-in server). Forwarding through the existing tunnel (a proxy endpoint on raylithd's port, or a `port.open` RPC multiplexed over the WebSocket) avoids new ssh connections. Show it in a preview tab (iframe) or open the system browser. Note the user does not want Raylith itself to be a browser app; an embedded preview tab is a different thing, but "Open in system browser" should be the default action. Effort M.

### adamraichu.zip-viewer (Zip Tools 3.18.0)

**What it does**
- Custom editor for zip-family files (zip, jar, vsix, whl, nupkg, epub, xlsx, ipa, crx, war, Minecraft packs...) listing entries with per-file "Get Preview", checkboxes and "Extract Selected Files Only".
- Commands: Extract (unzip) a zip file, Create a zip file from folder, Open a zip file with the custom editor, Compress file with GZip; a gzip editor for `.gz/.tgz/.svgz`.
- Settings: `zipViewer.zipTypes`, `textFileAssociations`, `gzipEditorEnabled`, `deleteOldFileWhenGzipping`, `unzippedSuffix`.

**How it works**: JavaScript zip/gzip libraries operating on file bytes read through VS Code's filesystem API (works remotely, slowly for big archives).

**Copying it into Raylith**: do it on the host in Go: `archive.list` (zip, tar, tar.gz via `archive/zip`, `archive/tar`, `compress/gzip`), `archive.read {entry}` (text entries open read-only in Monaco), `archive.extract {entries, dest}`, `archive.create {folder}`. Working on the host avoids sending whole archives over SSH. A viewer tab lists entries. Effort M.

### slevesque.vscode-zipexplorer (Zip File Explorer 0.3.1)

**What it does**: "Explore Zip File" from the explorer context menu adds a "Zip Explorer" tree view; click entries to view them; "Extract Element", "Extract Here", "Extract Files", "Clear view". Registers a `zip` language for `.zip`.

**Copying it into Raylith**: same archive RPCs as zip-viewer; optionally let the file tree expand an archive like a folder (read-only children). Effort S on top of zip-viewer.

### tyriar.luna-paint (Luna Paint 0.18.0)

**What it does**: a WebGL raster image editor as a custom editor for png, jpg, webp, bmp, tga, ico: layers and blend modes, tools (pencil, brush, eraser, fill, crop, select, colour picker, text...), resize/rotate/flip, import from clipboard (Ctrl+'), hot exit, image file inspection. About 86 commands and 50 keybindings.

**Copying it into Raylith**: not needed. An image viewer (zoom, pixel grid, checkerboard, dimensions, file size) via `fs.readBytes` covers what a code editor needs (S); editing belongs in a real image editor, and Claude can do scripted edits (resize, convert) with ImageMagick on the host.

### misodee.vscode-nbt (NBT Viewer 0.9.7)

**What it does**: custom editor for Minecraft NBT data (`.nbt`, `.dat`, `.mca`, `.mcstructure`, `.schematic`, `.litematic`, `.schem`) with a tree view and a 3D block view for structure files. The README warns it can corrupt files.

**Copying it into Raylith**: not needed for the core editor; a candidate for a future plugin system. Effort L if ever.

---

## 7. Formatting & editing helpers

The shared building block is the **formatter runner** described under isort: one daemon RPC that pipes a buffer through a configured tool on the host and returns the result, plus "Format Document" / "format on save" in the app. With an LSP bridge, `textDocument/formatting` from the language server is the other source.

### mohsen1.prettify-json (Prettify JSON 0.0.3)

**What it does**: one command, "Prettify JSON", that reformats the JSON in the editor.

**Copying it into Raylith**: Monaco's JSON worker (already loaded in `editor.ts`) provides document formatting; expose `editor.action.formatDocument` on a key (Shift+Alt+F) and in a command palette. Effort S.

### numso.prettier-standard-vscode (Prettier-Standard 1.0.2)

**What it does**: formats JavaScript with `prettier-standard` (Prettier + Standard style) on Format Document / Format Selection and on save; reads `.prettierrc`. Its `package.json` contributes nothing; it registers a document formatter at runtime.

**Copying it into Raylith**: formatter runner with `npx prettier-standard --stdin` (or `prettier --stdin-filepath <path>` for normal Prettier) on the host, using the project's own `node_modules`. Effort S.

### rifi2k.format-html-in-php (Format HTML in PHP 1.7.0)

**What it does**: formats the HTML portions of `.php` files with js-beautify, before any PHP formatter runs; "Format HTML in PHP" command, Ctrl+Alt+F, context menu, format on save; uses VS Code's `html.format.*` settings (wrap length, unformatted tags, indent inner HTML...).

**Copying it into Raylith**: Intelephense's formatter already handles mixed HTML/PHP, so through the LSP bridge this mostly comes free. Without it, run `js-beautify --type html` via the formatter runner. Effort S.

### oderwat.indent-rainbow (Indent-Rainbow 8.4.0)

**What it does**: colours each indentation level with alternating translucent colours, marks lines whose indentation is not a multiple of the tab size (`indentRainbow.errorColor`) and tab/space mixes (`tabmixColor`), a "light" mode that draws thin lines instead (`indicatorStyle`, `lightIndicatorStyleLineWidth`), per-language include/exclude, `ignoreLinePatterns`, `maxLinesInFile`, `updateDelay`.

**Copying it into Raylith**: Monaco already has indentation guides with active-guide highlighting (`guides.indentation`, `guides.highlightActiveIndentation`) and bracket pair colourisation (`bracketPairColorization.enabled`, `guides.bracketPairs`), which may be enough. For the rainbow look, compute ranges per indent level on model change (visible range only) and apply `deltaDecorations` with per-level CSS classes; mark error lines with a red class. Effort S.

---

## 8. Collaboration (people and agents)

### ms-vsliveshare.vsliveshare (Live Share 1.1.122)

**What it does**
- Share the open project with others in real time via a link; guests keep their own editor settings and cursors; follow/unfollow participants (Ctrl+Alt+F), follow to the side, focus participants.
- Share terminals (read-only or read/write), share local servers (ports) with guests, shared debugging sessions (`vslsShare`/`vslsJoin` debuggers), shared tasks, comments, co-author attribution in git.
- Session Details view, guest approval, block/remove participants, read-only guests, `liveshare.*` settings (31) for approvals, auto-share terminals/servers, follow behaviour, guest control of tasks/debug/commands/notebook cells.

**How it works**: Microsoft's relay service and accounts (GitHub/Microsoft sign-in); peer-to-peer when possible.

**Copying it into Raylith**: raylithd is already a single shared source of truth on the host, so the cheap form of collaboration is letting several Raylith clients attach to the same daemon (the token in `daemon.json` hints at this) and broadcasting what's already broadcast (`fs.changed`, agent events). Add presence (who is connected, which file/line) and follow mode as small RPC events. Both users watching the same Claude session is an easy, useful case. True simultaneous editing of one file needs a CRDT (Yjs over the WebSocket) instead of last-write-wins saves. Access is limited to people who can SSH to the host, with no relay, which is simpler and arguably safer. Effort L for co-editing; M for multi-attach + presence.

### anthropic.claude-code (Claude Code for VS Code 2.1.346)

**What it does**
- Claude Code agent in a panel (side bar, secondary side bar, editor tabs, or new window); bundles its own Claude Code; same sessions/settings/MCP servers as the CLI.
- Plan mode with commenting on parts of the plan before accepting; Manual mode where edits open as diffs you accept or reject wholesale or per change (Accept/Reject Proposed Changes, Accept/Reject Change at Cursor); Auto mode.
- Checkpoints: rewind code to an earlier message, fork the session from there.
- Many sessions: Sessions view, session history, groups, rename, archive/unarchive, mark unread, next/previous session, reopen closed session (Cmd+Shift+T), `archiveInactiveSessions`.
- Context: knows current file and selection (`attachOpenFile`, `attachSelection`), `@`-mentions for files/folders/terminal output (Alt+K), paste screenshots, "Add to Chat" from editor/explorer/SCM, add a notebook cell to chat.
- "Fix with Claude Code" on errors, warnings and failed tests (`showFixActions`); Resolve Merge Conflicts; Review Session Changes / Show Latest Changes.
- Slash commands, skills, MCP/hooks/plugins setup; `@browser` via Claude in Chrome; focus view (fold tool calls); quote reply / side question; prompt suggestions; context-usage indicator (`contextUsageThreshold`); `continueAfterReload` to resume an interrupted step; `claudeProcessWrapper` to start Claude through a wrapper (e.g. a container); `environmentVariables`; `usePythonEnvironment`; `initialPermissionMode`; `autosave` before Claude reads/edits.

**What it does that Raylith doesn't yet**: Raylith already streams Claude with tool cards, permission prompts, stop and resume, and its key advantage is that Claude runs on the host next to the code. Missing pieces: inline diff review with per-hunk accept/reject, `@`-mentions and automatic current-file/selection context, a list of multiple concurrent sessions, checkpoints/rewind, "Fix with Claude" from diagnostics/terminal/test failures, slash-command and MCP management UI, screenshot paste, plan commenting, context usage display, and continuing after a reload/disconnect.

**Copying it into Raylith**
- Selection/file context and `@`-mentions: UI only (file picker backed by `fs.list`, later search); send as text in `agent.send`.
- Per-hunk review: Claude's Edit/Write tool results already come through the stream; show them in the existing Monaco diff with per-hunk revert (apply inverse hunks via `fs.write`), or use `--permission-mode` with edits as permission prompts that show the diff before approval.
- Sessions list: the daemon can run several `claude` processes keyed by session id; the UI lists them with status (working / idle / waiting for permission).
- Rewind: Claude Code's own checkpoints aren't exposed headless the same way; a git-based approach (stash/commit snapshots in a hidden ref per turn under `.raylith`) gives "rewind files to before this message".
- "Fix with Claude": once diagnostics (LSP) or test results exist, a code action that pre-fills the prompt.
- Survive disconnect: the most important one for long runs (see Remote - SSH).
- Effort M for the set; each item is S-M.

---

## 9. Theming / icons

### vscode-icons-team.vscode-icons (vscode-icons 13.0.0)

**What it does**: a file icon theme (`vscode-icons`) with icons for hundreds of file types and folder names; customisation via `vsicons.associations.files` / `folders` (map extensions or names to icons, or add your own from `vsicons.customIconFolderPath`), presets (Angular, NestJS, official JS/TS/JSON/YAML icons, hide folder icons, hide explorer arrows), project auto-detection. Commands: Activate, Apply Icons Customization, toggle presets, Restore Default Icon Manifest.

**How it works**: generates a VS Code icon-theme JSON (`iconDefinitions` + `fileExtensions`, `fileNames`, `folderNames`, `languageIds`) pointing at SVGs.

**Copying it into Raylith**: give the file tree icons via the same data model: a map from file name, then extension, then language id to an SVG, plus folder names (open/closed). Simplest is to bundle an existing icon set; vscode-icons' code is MIT but its icons are CC BY-SA, Material Icon Theme is MIT. A step further is loading any VS Code icon-theme JSON + SVG folder, which makes these extensions' themes usable directly. Also use the icons in tabs and the Changes list. Effort S (bundled set) to M (theme loader).

### wayou.vscode-icons-mac (vscode-icons-mac 7.25.3)

**What it does**: a fork of vscode-icons (older base, 7.x) with classic macOS folder icons; same commands and `vsicons.*` settings (minus NestJS/YAML presets).

**Copying it into Raylith**: same as vscode-icons; if Raylith gets an icon-theme loader, offer the mac folder variant as a choice. Effort S.

---

## 10. Misc

### ms-vscode.vscode-serial-monitor (Serial Monitor 0.13.1)

**What it does**: a "Serial Monitor" panel (up to three instances) to read from and write to serial ports: pick port and baud rate (`customBaudRates`), data bits, stop bits, parity, line ending, timestamps (`timestampFormat`), logging to a file (`logFileDirectory`), Send Selected Text / Send Entire File, copy/paste, clear output. Runs on either side (`extensionKind: workspace, ui`), so it can open ports on the remote or the local machine.

**How it works**: a native serial library in the extension host and a webview terminal-like UI.

**Copying it into Raylith**: for devices attached to the host (a Raspberry Pi, a lab box), the zero-effort version is a terminal running `picocom -b 115200 /dev/ttyUSB0` or `screen`; Claude can also script serial I/O with pyserial. A dedicated panel would be a daemon `serial.list/open/write` (e.g. `go.bug.st/serial`) streaming into an xterm.js instance like `term.*`, plus a port/baud picker and send-file. Devices on the Mac would need the Tauri side to open ports instead. Effort S (terminal) / M (panel).

---

## Suggested order

The features that would add the most to Raylith's remote, Claude-centric workflow, in order:

1. **Daemon survives disconnects, and the app re-attaches** (Remote - SSH's reconnection and grace period). Long Claude runs, terminals and future Jupyter kernels must keep going when the laptop sleeps or the network drops; the uncommitted `daemon.json`/detach work in the tree is the start.
2. **Claude pane parity with the Claude Code extension**: current file/selection context, `@`-mentions, per-hunk accept/reject in the Monaco diff, several concurrent sessions with status, and git-snapshot rewind. This is the core of an agent-first editor and is mostly UI on top of RPCs that exist.
3. **Git blame and file/line history** (GitLens core, Git Graph's commit details). A `git.blame` + `git.log` RPC and Monaco decorations make it obvious what Claude changed versus what people wrote, for little effort.
4. **File tree operations, icons and new-window** (Duplicate, Open in new Instance, vscode-icons, SFTP upload/download). New/rename/duplicate/delete, Mac to host file transfer and file icons are basic expectations; one `fs.copy/rename/delete/mkdir` + `fs.readBytes/writeBytes` set covers them.
5. **Formatter runner on the host** (isort, Prettier-Standard, Format HTML in PHP, Prettify JSON). One exec-with-stdin RPC plus format-on-save handles every formatter the user has, using the project's own tool versions.
6. **LSP bridge in raylithd** (Intelephense, Pyright in place of Pylance, clangd in place of cpptools, Kotlin LSP, HTML/CSS servers, which also covers CSS class completion). One building block unlocks completion, go-to-definition, references, rename and diagnostics for every language, and diagnostics feed "Fix with Claude".
7. **Preview pane + binary reads** (Markdown Preview Enhanced, Svg Preview, vscode-pdf, Image preview, Zip viewers, a plain image viewer instead of Luna Paint). One sandboxed viewer tab handles Markdown (Claude writes a lot of it), SVG, PDF, images and archive listings.
8. **Port forwarding + Live Preview** (Live Preview, Remote - SSH forwarded ports). Seeing the web app or dev server running on the host from the Mac is part of the edit-run loop; forward through the existing tunnel and open in the system browser by default.
9. **Worktrees and a commit graph** (GitLens worktrees/agents, Git Graph). Running each Claude session in its own worktree lets agents work in parallel safely; the graph shows what they produced and lets you compare and review commits.
10. **DAP bridge and debug UI** (Python Debugger, PHP Debug, cpptools' GDB/LLDB). One debug UI plus adapters run on the host; PHP/Xdebug is especially easy because Xdebug already connects to localhost on the host.
11. **Python run/test/env support** (Python, Python Environments). Interpreter detection, run file / send selection to a REPL terminal, and a pytest view with "Fix with Claude" on failures; package management can stay with Claude.
12. **Notebooks** (Jupyter, Notebook Renderers, Jupyter Keymap, Cell Tags), staged: read-only `.ipynb` viewer, then `# %%` cells sent to an ipython terminal, then a full kernel-backed editor reusing the preview pane's sandboxed output renderers.

Small Monaco-only items to slip in at any point (each S): path completion via `fs.list` (Path Intellisense), colour swatches (Flutter Color), indentation colouring or Monaco's own guides (indent-rainbow), and syntax for ssh_config and nginx (Remote - SSH: Editing Configuration Files, NGINX Configuration; Kotlin is already in Monaco). Collaboration (Live Share) can start as several clients attached to one daemon with presence, after item 1. Skip Luna Paint, NBT Viewer and Jupyter Slide Show.

Shared building blocks:
- **Detached daemon + re-attach**: disconnect survival, long Claude runs, persistent Jupyter kernels, multi-client collaboration.
- **LSP bridge**: Intelephense, Pyright/basedpyright (Pylance-like), clangd (C/C++), Kotlin, HTML/CSS class completion, Format HTML in PHP (via Intelephense formatting), plus diagnostics for "Fix with Claude".
- **DAP bridge + debug UI**: debugpy, PHP Xdebug, GDB/LLDB for C/C++, Jupyter Debug Cell later.
- **Binary read + sandboxed preview pane**: Markdown, SVG, PDF, image hover/gutter, image viewer, zip listings, notebook outputs, HTML Live Preview.
- **Formatter/tool runner**: isort, Prettier-Standard, Prettify JSON, Format HTML in PHP, ruff/black/gofmt.
- **Git log/blame/show/worktree RPCs**: GitLens blame/history/worktrees, Git Graph, commit review.
- **Port forwarding over the existing tunnel**: Live Preview, dev servers, Jupyter server access, Live Share-style shared servers.

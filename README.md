# Raylith Editor

An agent-first code editor: **Claude Code + a file tree + an editor + a terminal**, running on any machine you can SSH to. It's a native Rust app (GPUI) plus a single-binary daemon (Go) that runs next to your code.

> Work in progress. See "Status" below.

## How it works

```
Raylith Editor (Rust + GPUI, macOS / Windows / Linux)
  └─ ssh -L 127.0.0.1:LOCAL:127.0.0.1:REMOTE host raylithd ...   (system ssh, key auth)
       └─ raylithd (Go, one static binary)
            ├─ files: list / read / write, fsnotify watch → live reload in the editor
            ├─ terminals: real PTYs (openpty on mac/linux, ConPTY on Windows)
            ├─ git: changes, history, file contents at any commit → diffs
            └─ claude -p --input-format stream-json --output-format stream-json
                       --permission-prompt-tool stdio   (the official Claude Code CLI)
```

- **Uses your Claude subscription, not the API.** raylithd runs the real `claude` CLI, so it uses whatever account that CLI is logged in with (Pro/Max). It removes `ANTHROPIC_API_KEY` / `ANTHROPIC_AUTH_TOKEN` from the agent's environment so a stray key can't silently switch you to API billing (`-allow-api-key` turns that off). Raylith never reads or stores credentials.
- **Permission prompts show in the UI.** Claude's "can I run this?" requests arrive as Allow/Deny cards; "Tell Claude instead…" denies with your own words.

### Claude tabs

You start on a tab with your latest conversation with Claude; files and more conversations open in tabs beside it. Double-click the empty part of the tab bar for a new Claude tab; right-click it for **New Claude** or **New Document**. Closing a Claude tab leaves its conversation running on the host; a window's only Claude tab stays if nothing else is open. A new document's first Cmd/Ctrl+S asks for its path in the tab (relative to the project, folders made as needed).

**Files that aren't text open in a preview tab.** Pictures (PNG, JPEG, GIF, WebP, SVG, BMP, TIFF, ICO, up to 64 MB) show in the tab, fitted to it or at their own size, with their dimensions; they reload when the file changes. Videos, audio, PDFs and any other binary file get a tab saying what they are, with **Play / Open in its app**: Raylith copies the file to this computer (into its cache, `Raylith/open/`) and opens it in the app the computer uses for that kind of file. Raylith doesn't play video or sound itself.

**Double-click a tab's title to rename it.** On a Claude tab it names the conversation, and the tab shows that name. The name is kept the way Claude Code keeps its own (a `custom-title` line in the session file), so it shows in the conversations and past lists, after reconnecting, and in `claude --resume`. On a file it renames the file on disk; the tree follows, and unsaved edits stay. On a new document it saves it under that name.

**Drag a tab** along the bar to reorder it. Pull it away from the bar and let go for a window of its own (or right-click it, **Move to New Window**), and drop it on another Raylith window's tab bar, on the same folder, to move it there. Unsaved edits and a half-written message go along; a file's undo history doesn't. Edit reviews stay with their conversation.

- **Several conversations at once.** Each is its own `claude` process on the host. The title button lists the open ones (a dot shows working or waiting for you, and `+N` counts the others) plus **past conversations** in this folder, read from Claude Code's own session files, which reopen with their messages. **New** starts another without stopping the rest.
- **Editor context.** The file you last looked at, and your selection in it, go along with your message, and so does what you selected in the file tree: a click on a file attaches it, as do Shift and Cmd/Ctrl multi-selects (the chips above the box; click one to stop sharing it). `@` completes files and folders in the project, and you can paste images. Drop files onto the Claude tab to attach them: images go along with your message, anything else (a PDF, a log, a whole folder) is uploaded to `.raylith/attachments/` on the host and @-mentioned so Claude reads it there. `Ctrl/Cmd+L` brings the tree's selected files (as `@` mentions) or selected terminal output along.
- **Edits open as a diff** in "Ask before edits" mode, with Claude's version open to change, then **Accept** (your version is what gets written) or **Reject**.
- **Plans and questions.** In Plan mode, Claude's plan arrives as a card: approve and switch to editing automatically or with prompts, or keep planning with feedback. Claude's multiple-choice questions show as buttons.
- **Rewind.** Hover one of your messages and choose Rewind to restore the code (Claude Code's file checkpoints) and/or the conversation (it forks the session at that point) to before it; the message comes back to the input box.
- **Thinking.** Claude's thinking streams in while it thinks and stays open under "Thought for Ns"; click that line to fold it to a one-line preview.
- **Mode, model and context.** New conversations start in Auto mode. Two dropdowns under the box list every permission mode and model, with the current one ticked, and change them live; the meter in the header shows how full the context is.
- **Slash commands.** `/` lists Claude Code's commands for this host (built-ins, your `.claude/commands`, skills and plugins) with a line on what each does, before your first message too. Raylith runs a few itself: `/clear` (new conversation), `/resume` (past ones), `/model opus|sonnet|haiku|default`, `/plan`, `/help`, and `/login` and `/doctor` (in the terminal). The rest, such as `/compact`, `/context`, `/usage`, `/init` and `/code-review`, go to Claude.
- **Install in one click.** If the host has no Claude Code, the Claude tab offers **Install Claude Code**: it runs Anthropic's installer in the terminal (into your home folder, no sudo), then starts the login with your subscription (`claude auth login --claudeai`) and goes away once you're signed in. A host logged in with an API key gets a warning, because that bills per token.
- **Status bar.** Along the bottom: the host, git branch and changed files, the cursor's line and column, conversations working or waiting for you, the conversation's model, mode and context, your plan's usage (the fullest limit; click for all of them with reset times), and the Claude Code version and plan. Usage comes from Claude Code's `/usage` (it doesn't call the model or use any of your limit), refreshed after turns and every 5 minutes; limits turn amber at 80% and red at 95%. With a Codex conversation on screen it's Codex instead, with its ChatGPT plan and its 5-hour and weekly limits, as codex-acp reports them while Codex runs; before Codex has run, the last ones Codex wrote in its own logs on the host (`~/.codex/sessions`).
- **Small on the host.** raylithd is one ~7 MB binary in `<project>/.raylith`. Claude Code is ~300 MB and its updater keeps every version it installs, so raylithd deletes the old ones from `~/.local/share/claude/versions`, keeping the one in use, anything newer, and anything locked or running (`-keep-claude-versions` turns this off). It also empties `.raylith/trash`: deletes older than 30 days go for good, and so do those that don't fit in 200 MB, counting from the newest. The last 24 hours always stay, whatever their size (`-trash-days` and `-trash-mb` change the limits, 0 means none).
- **One ssh process per window.** It forwards a local port to the daemon; closing it leaves nothing listening on your computer (the daemon itself keeps running on the host, see below).
- The daemon listens on `127.0.0.1` only and requires a random token per run.

### Codex (GPT)

A new conversation can talk to OpenAI's Codex instead: pick **Agent: Codex** under the message box before the first message, or right-click the tab bar for **New Codex**. raylithd runs [codex-acp](https://github.com/agentclientprotocol/codex-acp) on the host and speaks the [Agent Client Protocol](https://agentclientprotocol.com) to it (`acp.go`, `codex.go`), turning what Codex sends into the same messages Claude's are drawn from (`codexstream.go`). So thinking, text, tools, edits as diffs, permission prompts, the to-do list, context use, Stop, and running on after you disconnect all look and work the same. The mode and model menus list what Codex offers.

- **Install:** pick Codex on a host without it and click **Install Codex**: raylithd writes `~/.local/share/raylith/install-codex.sh` and the terminal runs it (`codexinstall.go`). It installs codex-acp, a Node package that brings Codex with it (about 390 MB), and first fetches Node into `~/.local/share/raylith-node` (about 200 MB, checked against nodejs.org's checksums) if the host has no npm. Codex has no build for FreeBSD. By hand, it's this, or pass `-codex /path/to/codex-acp` to raylithd:
  ```sh
  npm install --prefix ~/.local/share/codex-acp --ignore-scripts @agentclientprotocol/codex-acp
  ln -s ~/.local/share/codex-acp/node_modules/.bin/codex-acp ~/.local/bin/codex-acp
  ```
- **Sign-in:** an `OPENAI_API_KEY` or `CODEX_API_KEY` in raylithd's environment, else ChatGPT. On this computer that opens the browser; on a remote host Codex sends a link and a one-time code, which show in the conversation. The sign-in is kept in the host's `~/.codex`.
- **Switching:** the Model menu lists Claude's models and Codex's; picking one of the other agent's (or changing **Agent**) between turns hands the same conversation over. The agent taking over is told what happened since it last took part (`switch.go`), and each agent resumes its own conversation when switched back to, with its own mode and model. A conversation that has talked to Codex can't be rewound.
- **Not there for Codex:** rewind, past conversations, editing a change before allowing it, and a reason with a refusal (tell it in your next message instead). One message at a time: Codex takes none while it works.

### Settings

The gear in the top bar (⌘, or Ctrl+,) opens them, in two pages:

- **Raylith:** what every new conversation starts with (the agent, Claude's model and permission mode, Codex's model and mode) and the color a connection gets the first time.
- **The connection** (this computer or the host): its own picks, each "As Raylith says" until set, and its color. Its own go first.

They're kept in `settings.json` beside `state.json` (colors in `colors.json`). A conversation that hasn't started yet follows them as they change; the menus under the message box still change one conversation. New agent tabs are called "Agent" until the first message names them.

### Files, git and GitHub

- **Drop files from your computer onto the file tree** to upload them to the host: onto a folder, onto a file (its folder), or onto empty space (the project folder). Folders keep their structure; large files go up in 1 MB pieces with a progress bar; Raylith asks once before replacing anything.
- **Changes** lists what differs from the last commit; click one for a diff tab that follows your edits live (**Edit file** opens it), or revert it. A project that isn't on GitHub yet gets **Publish to GitHub…**: pick a name and Private or Public, and Raylith makes it a git repository with a first commit (after showing what that would upload; `.env` files, keys, `node_modules` and files over GitHub's limits are left out and added to `.gitignore` unless you tick them back in), creates the GitHub repository and pushes. It uses the GitHub CLI (`gh`) on the host, signed in to your account, and offers to install it and sign you in (in the terminal) if needed. Once published, the top of Changes links to the repository.
- **History** sits under the changed files in the same tab: the commits of every branch as a graph, with branch and tag labels. Click a commit for its message and files (pinned at the bottom), and a file for what that commit changed in it.
- **Files changed on disk** reload in their tabs; a tab with unsaved edits gets a ⚠ instead, and saving it asks before overwriting.
- **Tabs** close like Chrome's: after you close one with its ×, the next tab's × slides under the pointer until the pointer leaves the tab bar, so you can close several in a row. Right-click a tab for Close, Close Others and Close All.

## Requirements

- On the machine with the code: `git`, `gzip`, and `curl` or `wget`. Raylith installs `raylithd` itself (see below), and Claude Code in one click if it's missing.
- On your computer: `ssh` (built into macOS, Linux and Windows 10+) to the host. Keys work best; when ssh asks for something (a hardware key touch or PIN, a key passphrase, a password, a new host key) Raylith shows the prompt in its window. Cancel stops that connection attempt. Needs OpenSSH 8.4+ for the prompts. Raylith runs the same `ssh` your terminal does (it reads your login shell's PATH at startup); on macOS, hardware security keys (`id_ed25519_sk`) need Homebrew's OpenSSH (`brew install openssh`), because the built-in one can't use them and falls back to a password.
- To build: Go 1.22+ and Rust through rustup (the repo pins its toolchain in `rust-toolchain.toml`; rustup fetches it on first build). On Linux, GPUI also needs the usual X11/Wayland and Vulkan development packages.

## Build and run

```bash
cargo xtask daemon      # builds raylithd: this computer's + gzipped builds to install on hosts
cd native && cargo run  # run the app
cargo xtask build       # a numbered build: Raylith Editor.app + .dmg on macOS, a folder + .tar.gz/.zip elsewhere
```

`cargo xtask daemon` cross-builds raylithd (`CGO_ENABLED=0`) for Linux, macOS, FreeBSD and Windows on amd64 and arm64 into `dist/daemon/`.

### Version numbers

Same scheme as Reel: **vYY.WW.NN**, the ISO year . ISO week of the year . build number that week. NN goes up on every successful `cargo xtask build` (however small the change) and resets to 01 each new week; `cargo xtask version` prints the next one. The last version is kept in `VERSION` at the top of the repo (without the `v`), written only once a release build succeeded; `cargo xtask build --debug` makes a test build with the next number without writing it. The app shows its version next to its name in the top bar; builds made any other way (`cargo run`) show `dev`.

### Tests

```bash
cd native && cargo test                 # unit tests
cargo test -- --ignored                 # against a real raylithd in a temporary repository (after cargo xtask daemon), plus headless UI tests
RAYLITH_WIRE_HOST=myhost RAYLITH_WIRE_ROOT=~/code/x cargo test -- --ignored   # the same over ssh
cd daemon && go test ./...
```

### Connecting to a host

Open the app and pick a host. The list comes from `~/.ssh/config`, with one group per `Include`d file; name a group with a `# Group: Name` line at the top of its file, and edit any of them with its gear. Then pick the project folder: it autocompletes folders on that host as you type (dot folders last). Clicking a host picks it and double-clicking connects to it; folders you've used are listed under their host. Cmd-click (Ctrl-click) a host or folder to open it in a new window. Each window is named after the server it's on. Every server also has its own color, in the status bar's corner, on the message box and its Send button, on the terminal and in the host list, so a prompt doesn't end up on the wrong one; it's picked the first time you connect, and clicking the server's name at the bottom left changes it. On Linux and Windows the dark top bar replaces the system title bar and carries its own minimize, maximize and close buttons.

On connect, Raylith installs the daemon **inside the project**: connecting to `/srv/site` puts it in `/srv/site/.raylith/raylithd`. It checks `.raylith/version` each time and uploads a new build only when the app's differs (Linux, macOS and FreeBSD on amd64/arm64). `.raylith/` holds a `*` `.gitignore`, so it never shows up as a change, and the file tree hides it. You need write access to the project folder.

### Disconnecting doesn't stop Claude

raylithd runs **detached** on the host (its own session, `-detach`), one per project, and records itself in `.raylith/daemon.json` (pid, port, token, version, busy; mode 0600). The app's ssh only forwards a port to it. Close the window, sleep the laptop or lose the network, and a Claude turn keeps running; connect again and the app finds the daemon, reattaches, and replays the conversation, including any permission prompt still waiting for you. A daemon exits once it has had no clients and nothing working or waiting for you for as long as Settings says (24 hours unless you change it, for Raylith or per server; "Right away" exits as soon as that's so, "Never" keeps it). Another setting decides whether closing or disconnecting the last window on a project leaves its running prompts going or stops them (questions turned down, commands ended). It notes the Claude conversations it had open in `.raylith/open.json`, and the next one opens them again, idle until you send something (Codex conversations aren't brought back). While it runs it also keeps what the project's window had open (its tabs in order, the one in front, the terminal, Files or Changes, the open folders), so connecting again, from either computer, opens the window as you left it. When the app has a newer raylithd, it replaces the old daemon only while it's idle. Logs go to `.raylith/daemon.log`. Terminals still close on disconnect.

## Layout

| Path | What |
|---|---|
| `daemon/` | raylithd: `server.go` (WebSocket RPC), `fs.go`, `fsbytes.go` (binary files a piece at a time), `find.go` (@ file search), `inspect.go` (Inspect, rename, new, trash), `watch.go`, `term.go`, `git.go`, `agent.go` (Claude Code sessions), `acp.go`, `codex.go`, `codexstream.go` and `codexlimits.go` (Codex conversations and plan limits), `sessions.go` (rewind, past conversations), `claude.go` (install and login state, commands, usage), `github.go` (Publish to GitHub), `upload.go` (dropped files), `claudeprune.go` and `trashgc.go` (remove old Claude Code versions and old deletes) |
| `native/src/` | The app: `main.rs` (windows), `connect.rs` (hosts and folders), `workspace.rs` (files, status bar, layout; `workspace/tabs.rs` the tab bar and dragging, `workspace/carry.rs` tabs between windows, `workspace/naming.rs` renaming from a tab), `agent.rs` (a Claude tab), `review.rs` (edit review), `files.rs` (explorer), `upload.rs` (dropped files), `inspect.rs`, `terminal.rs` (alacritty_terminal), `git.rs` (Changes, History, GitHub), `diffview.rs`, `preview.rs` (pictures shown, other binary files opened outside), `icons.rs`, `theme.rs` (Azule), `seam.rs` (where areas meet), `design_tests.rs` (holds the code to the design guide), `motion.rs` (animations and the stacked tabs), `wheel.rs` (smooth wheel scrolling), `rpc.rs` (raylithd's WebSocket), `store.rs` (recent folders), `servers.rs` (a color per server) |
| `crates/raylith-connect/` | ssh and the daemon: installing raylithd on a host, starting or reattaching to it, port forwarding, ssh prompts (askpass), `~/.ssh/config` |
| `xtask/` | `cargo xtask`: daemon builds, numbered app builds and bundles (no Node needed) |
| `docs/` | `design.md`, the rules the interface follows (read it before changing how something looks); notes, such as which VS Code extensions Raylith could copy and how (written when the client was a Tauri app) |

Keys: `Ctrl/Cmd+S` save · `Ctrl/Cmd+W` close tab · `Ctrl+Tab` / `Ctrl+Shift+Tab` next / previous tab · `Ctrl/Cmd+L` show Claude (with the tree or terminal selection) · `` Ctrl+` `` toggle terminal · `Ctrl/Cmd+Shift+N` new window · Enter send, Shift+Enter newline. In the terminal, Cmd+C / V / K (Ctrl+Shift+C / V / K elsewhere) copy, paste and clear. In the tree, a click selects (and attaches the selection to your next message to Claude), Shift extends, Cmd/Ctrl adds or removes one, and a double-click or Enter opens a file in the editor. Right-click a file or folder for **Inspect** (size, lines, encoding, dates, permissions, symlink target, git status and last commit), Open, Add to Claude, Copy Path, Rename (F2), New File/Folder and Delete (Cmd+Backspace). Delete moves things to `.raylith/trash/<time>/` rather than removing them; they stay there for at least a day, and up to 30.

## Status

Working: connect, file tree with uploads, editor tabs with live reload and conflict marking, git changes with diffs and revert, history, Publish to GitHub, terminal, the status bar, and the Claude tabs described above.

Not done yet: search (ripgrep), LSP, multiple terminals, Windows hosts for the auto-installer, reconnecting without a reload, settings UI, Linux and Windows installers, and code signing for releases.

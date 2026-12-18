# Raylith Editor

An agent-first code editor: **Claude Code + a file tree + Monaco + a terminal**, running on any machine you can SSH to. It's a small native app (Tauri) plus a single-binary daemon (Go) that runs next to your code.

> Work in progress. See "Status" below.

## How it works

```
Raylith Editor (Tauri, macOS / Windows / Linux)
  └─ ssh -L 127.0.0.1:LOCAL:127.0.0.1:REMOTE host raylithd ...   (system ssh, key auth)
       └─ raylithd (Go, one static binary)
            ├─ files: list / read / write, fsnotify watch → live reload in the editor
            ├─ terminals: real PTYs (openpty on mac/linux, ConPTY on Windows)
            ├─ git: changed files + HEAD contents → Monaco diff review
            └─ claude -p --input-format stream-json --output-format stream-json
                       --permission-prompt-tool stdio   (the official Claude Code CLI)
```

- **Uses your Claude subscription, not the API.** raylithd runs the real `claude` CLI, so it uses whatever account that CLI is logged in with (Pro/Max). It removes `ANTHROPIC_API_KEY` / `ANTHROPIC_AUTH_TOKEN` from the agent's environment so a stray key can't silently switch you to API billing (`-allow-api-key` turns that off). Raylith never reads or stores credentials.
- **Permission prompts show in the UI.** Claude's "can I run this?" requests arrive as Allow/Deny cards; "Tell Claude instead…" denies with your own words.

### The Claude tab

Claude is the first tab in the editor area and the one you start on; files open in tabs after it. Double-click the empty part of the tab bar for a new file; the first Cmd/Ctrl+S asks for its path in the tab (relative to the project, folders made as needed).

- **Several conversations at once.** Each is its own `claude` process on the host. The title button lists the open ones (a dot shows working or waiting for you, and `+N` counts the others) plus **past conversations** in this folder, read from Claude Code's own session files, which reopen with their messages. **New** starts another without stopping the rest.
- **Editor context.** The file you last looked at, and your selection in it, go along with your message (the chip above the box; click it to stop sharing). `@` completes files and folders in the project, and you can paste images. Drop files onto the Claude tab to attach them: images go along with your message, anything else (a PDF, a log, a whole folder) is uploaded to `.raylith/attachments/` on the host and @-mentioned so Claude reads it there. `Ctrl/Cmd+L` brings the tree's selected files (as `@` mentions) or selected terminal output along.
- **Edits open as a diff** in "Ask before edits" mode: change the proposed side or undo parts with the arrows, then **Accept** (your version is what gets written) or **Reject**.
- **Plans and questions.** In Plan mode, Claude's plan arrives as a card: approve and switch to editing automatically or with prompts, or keep planning with feedback. Claude's multiple-choice questions show as buttons.
- **Rewind.** Hover one of your messages and choose Rewind to restore the code (Claude Code's file checkpoints) and/or the conversation (it forks the session at that point) to before it; the message comes back to the input box.
- **Thinking.** Claude's thinking streams in while it thinks, then folds to "Thought for Ns" with a one-line preview; click it to read it all. (raylithd asks Claude Code for summarized thinking; without that it arrives empty.)
- **Mode, model and context.** New conversations start in Auto mode. Pickers under the box change the permission mode and model live; the meter in the header shows how full the context is.
- **Slash commands.** `/` lists Claude Code's commands for this host (built-ins, your `.claude/commands`, skills and plugins) with a line on what each does, before your first message too. Raylith runs a few itself: `/clear` (new conversation), `/resume` (past ones), `/model opus|sonnet|haiku|default`, `/plan`, `/help`, and `/login` and `/doctor` (in the terminal). The rest, such as `/compact`, `/context`, `/usage`, `/init` and `/code-review`, go to Claude.
- **Install in one click.** If the host has no Claude Code, the Claude tab offers **Install Claude Code**: it runs Anthropic's installer in the terminal (into your home folder, no sudo), then starts the login with your subscription (`claude auth login --claudeai`) and goes away once you're signed in. A host logged in with an API key gets a warning, because that bills per token.
- **Status bar.** Along the bottom: the host, git branch and changed files, the conversation's model, mode and context, conversations working or waiting for you, your plan's usage (the fullest limit; click for all of them with reset times), and the Claude Code version and plan. Usage comes from Claude Code's `/usage` (it doesn't call the model or use any of your limit), refreshed after turns and every 5 minutes; limits turn amber at 80% and red at 95%.
- **Small on the host.** raylithd is one ~7 MB binary in `<project>/.raylith`. Claude Code is ~300 MB and its updater keeps every version it installs, so raylithd deletes the old ones from `~/.local/share/claude/versions`, keeping the one in use, anything newer, and anything locked or running (`-keep-claude-versions` turns this off).
- **One ssh process per session.** It forwards the port and runs the daemon. Closing it stops the daemon, and nothing stays listening.
- The daemon listens on `127.0.0.1` only and requires a random token per run.

### Files, git and GitHub

- **Drop files from your computer onto the file tree** to upload them to the host: onto a folder, onto a file (its folder), or onto empty space (the project folder). Folders keep their structure; large files go up in pieces with a progress bar; Raylith asks before replacing anything.
- **Changes** lists what differs from the last commit, with the commit history below it. A project that isn't on GitHub yet gets **Publish to GitHub…**: pick a name and Private or Public, and Raylith makes it a git repository with a first commit (after showing what that would upload; `.env` files, keys, `node_modules` and files over GitHub's limits are left out and added to `.gitignore` unless you tick them back in), creates the GitHub repository and pushes. It uses the GitHub CLI (`gh`) on the host, signed in to your account, and offers to install it and sign you in (in the terminal) if needed. Once published, the top of Changes links to the repository.
- **History** sits under the changed files in the same tab: the commits of every branch as a graph, with branch and tag labels. Click a commit for its message and files (pinned at the bottom), and a file for what that commit changed in it.
- **Tabs** close like Chrome's: after you close one with its ×, the next tab's × slides under the pointer until the pointer leaves the tab bar, so you can close several in a row.

## Requirements

- On the machine with the code: `git`, `gzip`, and `curl` or `wget`. Raylith installs `raylithd` itself (see below), and Claude Code in one click if it's missing.
- On your computer: `ssh` (built into macOS, Linux and Windows 10+) to the host. Keys work best; when ssh asks for something (a hardware key touch or PIN, a key passphrase, a password, a new host key) Raylith shows the prompt in its window. Cancel stops that connection attempt. Needs OpenSSH 8.4+ for the prompts. Raylith runs the same `ssh` your terminal does (it reads your login shell's PATH at startup); on macOS, hardware security keys (`id_ed25519_sk`) need Homebrew's OpenSSH (`brew install openssh`), because the built-in one can't use them and falls back to a password.
- To build: Go 1.22+, Node 20+, Rust (stable) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

## Build and run

```bash
cd app
npm install
npm run daemon          # builds raylithd: the local sidecar + gzipped builds to install on hosts
npm run tauri dev       # run the app
npm run build:app       # make an installer (.dmg / .msi / .deb / .AppImage), numbered (below)
```

### Version numbers

Same scheme as Reel: **vYY.WW.NN**, the ISO year . ISO week of the year . build number that week. NN goes up on every successful `npm run build:app` (however small the change) and resets to 01 each new week. The last version is kept in `VERSION` at the top of the repo (without the `v`), written only once the build succeeded. The app shows its version next to its name in the top bar; builds made any other way (`npm run tauri dev`, a plain `tauri build`) show `dev`. Installers carry the same number without leading zeros (`26.51.2` for v26.51.02), since their formats need semver.

### Connecting to a host

Open the app, choose **SSH host**, and pick a host. The list comes from `~/.ssh/config`, with one group per `Include`d file; name a group with a `# Group: Name` line at the top of its file. Then pick the project folder: it autocompletes folders on that host as you type (dot folders last). Clicking a folder in the list fills it in; **Connect** connects. Each window is named after the server it's on. On Linux and Windows the dark top bar replaces the system title bar and carries its own minimize, maximize and close buttons.

On connect, Raylith installs the daemon **inside the project**: connecting to `/srv/site` puts it in `/srv/site/.raylith/raylithd`. It checks `.raylith/version` each time and uploads a new build only when the app's differs (Linux, macOS and FreeBSD on amd64/arm64). `.raylith/` holds a `*` `.gitignore`, so it never shows up as a change, and the file tree hides it. You need write access to the project folder.

### Disconnecting doesn't stop Claude

raylithd runs **detached** on the host (its own session, `-detach`), one per project, and records itself in `.raylith/daemon.json` (pid, port, token, version, busy; mode 0600). The app's ssh only forwards a port to it. Close the window, sleep the laptop or lose the network, and a Claude turn keeps running; connect again and the app finds the daemon, reattaches, and replays the conversation, including any permission prompt still waiting for you. A daemon exits after 12 hours with no clients and no turn running. When the app has a newer raylithd, it replaces the old daemon only while it's idle. Logs go to `.raylith/daemon.log`. Terminals still close on disconnect.

### Browser dev mode (no Tauri)

```bash
cd daemon && go run . -root ~/code/myproject -listen 127.0.0.1:7777
# prints {"addr":"127.0.0.1:7777","token":"…"}
cd app && npm run dev
# open http://localhost:5173/?ws=ws://127.0.0.1:7777/ws&token=<token>
```

## The native app (native/)

The client is moving to native Rust ([GPUI](https://www.gpui.rs) with gpui-component; no web view), with the same daemon. It does what `app/` does; `app/` stays until it's retired.

```bash
cargo xtask daemon      # raylithd: this computer's + gzipped builds to install on hosts (dist/daemon/)
cd native && cargo run  # run the app
cargo xtask build       # a numbered build: Raylith Editor.app + .dmg on macOS, a folder + .tar.gz/.zip elsewhere
cargo xtask build --debug   # a test build: numbered the same, but VERSION is left alone
```

Tests: `cd native && cargo test` (unit tests) and `cargo test -- --ignored` (against a real raylithd in a temporary repository, after `cargo xtask daemon`, plus headless UI tests on GPUI's test platform). `RAYLITH_WIRE_HOST=myhost` runs the raylithd tests over ssh. Rust is pinned in `native/rust-toolchain.toml`.

Where it differs from `app/`:
- **Explorer:** a click selects, and the selection goes with your next message to Claude (the "selected" chip under the message box; click the chip to stop sharing it). A double-click or Enter opens a file in the editor. Rename is in the right-click menu and on F2.
- **Tabs:** double-click a tab's title to rename. On a file it renames the file on disk; on a new document it saves it under that name; on the Claude tab it names the conversation. The name is kept the way Claude Code keeps its own (a `custom-title` line in the session file), so it shows in the conversations and Past lists, after reconnecting, and in `claude --resume`. Double-clicking the empty tab bar starts a new conversation.
- **Message box:** the permission mode and the model are dropdowns.
- **Connect screen:** Cmd-click (Ctrl-click) a host or folder to open it in a new window; the gears open the ssh config files.

| Path | What |
|---|---|
| `native/src/` | `main.rs` (windows), `connect.rs` (hosts and folders), `workspace.rs` (tabs, status bar, layout; `workspace/naming.rs` tab renaming), `agent.rs` (Claude tab), `review.rs` (edit review), `files.rs` (explorer), `upload.rs` (dropped files), `inspect.rs`, `terminal.rs` (alacritty_terminal), `git.rs` (Changes, History, GitHub), `diffview.rs`, `icons.rs`, `theme.rs` (Azule), `rpc.rs`, `store.rs` (recent folders) |
| `crates/raylith-connect/` | ssh and the daemon: installing raylithd on a host, starting or reattaching to it, port forwarding, ssh prompts, `~/.ssh/config` |
| `xtask/` | `cargo xtask`: daemon builds, numbered app builds and bundles (no Node needed) |

## Layout

| Path | What |
|---|---|
| `daemon/` | raylithd: `server.go` (WebSocket RPC), `fs.go`, `find.go` (@ file search), `inspect.go` (Inspect, rename, new, trash), `watch.go`, `term.go`, `git.go`, `agent.go` (Claude Code sessions), `sessions.go` (rewind, past conversations), `claude.go` (install and login state, commands, usage), `github.go` (Publish to GitHub), `upload.go` (dropped files) |
| `app/src/` | UI: `agent.ts` (Claude tab), `composer.ts` (message box), `editor.ts` (tabs, Monaco, diffs, edit review), `tree.ts` (explorer and its menu), `icons.ts`, `inspect.ts`, `changes.ts`, `terminal.ts`, `connect.ts`, `claude.ts` (install/login card, usage), `statusbar.ts`, `github.ts`, `history.ts` (commit graph), `upload.ts`, `styles.css` (Azule theme) |
| `app/src-tauri/` | Native shell: `lib.rs` spawns ssh/raylithd and returns the URL + token |

Keys: `Ctrl/Cmd+S` save · `Ctrl/Cmd+L` show Claude (with the tree or terminal selection) · `` Ctrl+` `` toggle terminal · Enter send, Shift+Enter newline. In the tree, a click selects, Shift extends, Cmd/Ctrl adds or removes one, and double-click or Enter opens. Right-click a file or folder for **Inspect** (size, lines, encoding, dates, permissions, symlink target, git status and last commit), Open, Add to Claude, Copy Path, Rename (F2), New File/Folder and Delete (Cmd+Backspace). Delete moves things to `.raylith/trash/<time>/` rather than removing them.

## Status

Working in this scaffold: connect, file tree, Monaco tabs with live reload and conflict marking, git changes list with diff and revert, terminal, and the Claude tab described above.

Not done yet: search (ripgrep), LSP, multiple terminals, Windows hosts for the auto-installer, reconnecting without a reload, settings UI, and code signing for releases.

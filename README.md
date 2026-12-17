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
- **Editor context.** The file you last looked at, and your selection in it, go along with your message (the chip above the box; click it to stop sharing). `@` completes files and folders in the project, `/` completes Claude Code's commands, and you can paste or drop images. `Ctrl/Cmd+L` brings the tree's selected files (as `@` mentions) or selected terminal output along.
- **Edits open as a diff** in "Ask before edits" mode: change the proposed side or undo parts with the arrows, then **Accept** (your version is what gets written) or **Reject**.
- **Plans and questions.** In Plan mode, Claude's plan arrives as a card: approve and switch to editing automatically or with prompts, or keep planning with feedback. Claude's multiple-choice questions show as buttons.
- **Rewind.** Hover one of your messages and choose Rewind to restore the code (Claude Code's file checkpoints) and/or the conversation (it forks the session at that point) to before it; the message comes back to the input box.
- **Thinking.** Claude's thinking streams in while it thinks, then folds to "Thought for Ns" with a one-line preview; click it to read it all. (raylithd asks Claude Code for summarized thinking; without that it arrives empty.)
- **Mode, model and context.** Pickers under the box change the permission mode and model live; the meter in the header shows how full the context is.
- **One ssh process per session.** It forwards the port and runs the daemon. Closing it stops the daemon, and nothing stays listening.
- The daemon listens on `127.0.0.1` only and requires a random token per run.

## Requirements

- On the machine with the code: `git`, `gzip`, and Claude Code (`claude`), logged in once (run `claude` interactively and sign in). Raylith installs `raylithd` itself (see below).
- On your computer: `ssh` (built into macOS, Linux and Windows 10+) with **key-based auth** to the host. Raylith runs ssh with `BatchMode=yes`, so password prompts fail instead of hanging.
- To build: Go 1.22+, Node 20+, Rust (stable) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

## Build and run

```bash
cd app
npm install
npm run daemon          # builds raylithd: the local sidecar + gzipped builds to install on hosts
npm run tauri dev       # run the app
npm run tauri build     # make an installer (.dmg / .msi / .deb / .AppImage)
```

### Connecting to a host

Open the app, choose **SSH host**, and pick a host. The list comes from `~/.ssh/config`, with one group per `Include`d file; name a group with a `# Group: Name` line at the top of its file. Then pick the project folder: it autocompletes folders on that host as you type.

On connect, Raylith installs the daemon **inside the project**: connecting to `/srv/site` puts it in `/srv/site/.raylith/raylithd`. It checks `.raylith/version` each time and uploads a new build only when the app's differs (Linux, macOS and FreeBSD on amd64/arm64). `.raylith/` holds a `*` `.gitignore`, so it never shows up as a change, and the file tree hides it. You need write access to the project folder; to use a daemon installed somewhere else instead, fill in **raylithd on the host**.

### Disconnecting doesn't stop Claude

raylithd runs **detached** on the host (its own session, `-detach`), one per project, and records itself in `.raylith/daemon.json` (pid, port, token, version, busy; mode 0600). The app's ssh only forwards a port to it. Close the window, sleep the laptop or lose the network, and a Claude turn keeps running; connect again and the app finds the daemon, reattaches, and replays the conversation, including any permission prompt still waiting for you. A daemon exits after 12 hours with no clients and no turn running. When the app has a newer raylithd, it replaces the old daemon only while it's idle. Logs go to `.raylith/daemon.log`. Terminals still close on disconnect.

### Browser dev mode (no Tauri)

```bash
cd daemon && go run . -root ~/code/myproject -listen 127.0.0.1:7777
# prints {"addr":"127.0.0.1:7777","token":"…"}
cd app && npm run dev
# open http://localhost:5173/?ws=ws://127.0.0.1:7777/ws&token=<token>
```

## Layout

| Path | What |
|---|---|
| `daemon/` | raylithd: `server.go` (WebSocket RPC), `fs.go`, `find.go` (@ file search), `inspect.go` (Inspect, rename, new, trash), `watch.go`, `term.go`, `git.go`, `agent.go` (Claude Code sessions), `sessions.go` (rewind, past conversations) |
| `app/src/` | UI: `agent.ts` (Claude tab), `composer.ts` (message box), `editor.ts` (tabs, Monaco, diffs, edit review), `tree.ts` (explorer and its menu), `icons.ts`, `inspect.ts`, `changes.ts`, `terminal.ts`, `connect.ts`, `styles.css` (Azule theme) |
| `app/src-tauri/` | Native shell: `lib.rs` spawns ssh/raylithd and returns the URL + token |

Keys: `Ctrl/Cmd+S` save · `Ctrl/Cmd+L` show Claude (with the tree or terminal selection) · `` Ctrl+` `` toggle terminal · Enter send, Shift+Enter newline. In the tree, a click selects, Shift extends, Cmd/Ctrl adds or removes one, and double-click or Enter opens. Right-click a file or folder for **Inspect** (size, lines, encoding, dates, permissions, symlink target, git status and last commit), Open, Add to Claude, Copy Path, Rename (F2), New File/Folder and Delete (Cmd+Backspace). Delete moves things to `.raylith/trash/<time>/` rather than removing them.

## Status

Working in this scaffold: connect, file tree, Monaco tabs with live reload and conflict marking, git changes list with diff and revert, terminal, and the Claude tab described above.

Not done yet: search (ripgrep), LSP, multiple terminals, Windows hosts for the auto-installer, reconnecting without a reload, settings UI, and code signing for releases.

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
- **Permission prompts show in the UI.** Claude's "can I run this?" requests arrive as Allow/Deny cards.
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
| `daemon/` | raylithd: `server.go` (WebSocket RPC), `fs.go`, `watch.go`, `term.go`, `git.go`, `agent.go` (Claude Code bridge) |
| `app/src/` | UI: `agent.ts` (Claude pane), `editor.ts` (Monaco + diff), `tree.ts`, `changes.ts`, `terminal.ts`, `connect.ts`, `styles.css` (Azule theme) |
| `app/src-tauri/` | Native shell: `lib.rs` spawns ssh/raylithd and returns the URL + token |

Keys: `Ctrl/Cmd+S` save · `Ctrl/Cmd+L` focus Claude · `` Ctrl+` `` toggle terminal · Enter send, Shift+Enter newline.

## Status

Working in this scaffold: connect, file tree, Monaco tabs with live reload and conflict marking, git changes list with diff and revert, terminal, Claude streaming with tool cards, permission prompts, stop, and session resume.

Not done yet: search (ripgrep), LSP, multiple terminals, earlier messages when resuming a session, Windows hosts for the auto-installer, reconnecting without a reload, settings UI, and code signing for releases.

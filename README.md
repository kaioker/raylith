# Raylith Editor

An editor for agentic work on the machines your code lives on. You pick a host from your `~/.ssh/config`, pick a folder, and say what you need done. The agent works right there, with a file tree, an editor, git and a terminal beside it. **It works with Claude Code and with Codex, and you can swap them halfway:** the same conversation goes on with the other agent, which is told what happened so far.

Raylith is a native Rust app (GPUI) for macOS, Linux and Windows, plus `raylithd`, a single Go binary it installs on the host. The agents run there, under raylithd, so they keep working when you close the laptop.

**[kaioker.github.io/raylith](https://kaioker.github.io/raylith/)** shows what it looks like, and **[the guide](https://kaioker.github.io/raylith/guide/)** says how to use it, step by step.

> Work in progress: see [Status](#status).

- [Install](#install)
- [How it works](#how-it-works)
- [Using Raylith](#using-raylith): connecting · the window · working with an agent · switching agents · Claude Code · Codex · files and git · settings · leaving and coming back
- [Requirements](#requirements) · [Build, run and test](#build-run-and-test) · [Layout](#layout) · [Keys](#keys) · [Status](#status) · [Credits](#credits) · [License](#license)

## Install

On a Mac with Apple silicon, or Linux, in a terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/kaioker/raylith/main/install.sh | sh
```

On Windows 10 or 11, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/kaioker/raylith/main/install.ps1 | iex
```

Either installs the newest [release](https://github.com/kaioker/raylith/releases/latest), for you alone and without asking for an administrator:

| | Where it goes | Taking it off again |
|---|---|---|
| **Mac** | `/Applications/Raylith Editor.app` | drag it to the Trash |
| **Linux** | `~/.local/share/raylith-editor`, a menu entry (`~/.local/share/applications/com.raylith.editor.desktop`) and a link (`~/.local/bin/raylith`) | `sh ~/.local/share/raylith-editor/install.sh remove` |
| **Windows** | `%LOCALAPPDATA%\Programs\Raylith Editor` and the Start menu | Settings > Apps |

Linux has to be from 2022 or later (glibc 2.35), on Intel, AMD or ARM.

**Updates.** Each time it starts, Raylith asks GitHub for the newest release (nothing about you is sent) and offers it if there's one. **Update** downloads it, checks that it's signed with Raylith's release key, and restarts Raylith with the same folders open. **Check for Updates…** in the menu asks any time. Running the command above again updates it too.

**Downloads.** The release also has a `.dmg` for the Mac (drag Raylith Editor to Applications) and a `setup.exe` for Windows. They aren't signed with an Apple or Microsoft certificate, so the first time, macOS won't open it until you press **Open Anyway** in System Settings > Privacy & Security, and Windows may want **More info**, then **Run anyway**.

On an Intel Mac, [build it](#build-run-and-test).

## How it works

```
Raylith Editor (Rust + GPUI)
  └─ ssh -L 127.0.0.1:LOCAL:127.0.0.1:REMOTE host …     your own ssh, your keys
       └─ raylithd (Go, one static binary in ~/.raylith/)
            ├─ files: list, read, write, search names (@), watch for changes
            ├─ terminal: a real PTY (openpty; ConPTY on Windows)
            ├─ git: changes, history, any file at any commit; gh for GitHub, glab for GitLab
            ├─ claude -p --input-format stream-json --output-format stream-json
            │          --permission-prompt-tool stdio        (the official Claude Code CLI)
            └─ codex-acp, over the Agent Client Protocol     (OpenAI's Codex)
```

- **Your subscription, not the API.** raylithd runs the real `claude` CLI, logged in with your Pro or Max plan. It removes `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` from Claude's environment so a stray key can't switch you to per-token billing (`-allow-api-key` turns that off). Raylith never reads or stores credentials.
- **Nothing exposed.** The daemon listens on `127.0.0.1` only, with a random token per run, and runs as you (no root). The app reaches it through one ssh port forward per window.
- **One daemon per project.** It runs from `~/.raylith`, never from the project ([What's on the server](#whats-on-the-server)), and detached, so it outlives the window: see [Leaving and coming back](#leaving-and-coming-back).

## Using Raylith

### Connecting

The hosts screen fills the window: hosts on the left, the form on the right. It lists your `~/.ssh/config` hosts, one group per `Include`d file (name a group with a `# Group: Name` line at the top of its file; the gear beside a group opens that file, and the caret folds the group). Each host shows as a large **NAME**, with a dot in its color once you've connected, under a dark group bar that folds away; hover it for its `user@hostname`. The filter on the top line finds hosts and folders. Folders you've opened are listed with their host in smaller type, by name (hover one for its path; two of the same name also show the folder they're in), beside its name in as many columns as the window has room for (under it in a narrow window), so a server with dozens stays short. Right-click a folder for **Connect**, **Open in New Window**, **Copy Path** and **Remove from List** (which leaves the folder itself alone). Rename a host in your ssh config and its folders, color and settings go along, as long as its address stays the same. A host you typed by hand (`root@10.0.0.5`) is under **Other hosts** until your config has one with that address and user; its folders then move there. If a rename changed the address too, they're under the old name in **Other hosts**: right-click it and pick its new name under **This Host Is Now**. What the form holds is highlighted and scrolled into view: the folder if it's one in the list, else its host, whether it was filled in from last time or you typed it.

- Click a host to fill in the form with its home folder (`~`), or one of its folders for that folder; double-click to connect, Cmd-click (Ctrl-click) to open it in a new window.
- The project folder lists folders on the host as you type. Click one, or ↑ ↓ and Enter, to pick it; Tab takes the first (or the one the arrows are on) and lists what's inside; Escape closes the list. Enter with nothing picked closes it too, and the next Enter connects.
- When ssh asks for something (a security-key touch or PIN, a passphrase, a password, a new host key) Raylith shows the prompt in its window. **Close** (on the prompt, or beside the spinning Connect when nothing is being asked) stops the connect: the prompt is cancelled and the attempt's ssh is killed, and if it still hasn't stopped two seconds later the form lets it go and is ready again. A key-touch notice never holds ssh up: it stays in the window until that ssh is done with the key (a minute at most), and its Close stops that ssh.

**Hosts that can't have raylithd** (a firewall, a switch, a locked-down box): put a `# raylith-exempt` comment in the host's block in your ssh config. ssh ignores comments, so nothing else changes.

```
Host firewall
    HostName 10.0.0.1
    User admin
    # raylith-exempt
```

Raylith lists it as **ssh only**, asks for no folder and installs nothing on it. Connecting opens a window with just a terminal, logged in with your own `ssh`, which asks for keys and passwords right there. When the login ends, any key starts it again.

On connect, Raylith installs raylithd if the server doesn't have this build of it yet. Hosts can be Linux, macOS or FreeBSD, amd64 or arm64.

**Every server has its own color**, so a prompt doesn't go to the wrong one: it's the accent all over that server's windows, from the lines along the top and bottom to your messages, the message box, buttons and what's selected. The hosts screen and settings are Raylith's own, and teal. It's picked the first time you connect; click the server's name in the bottom-left corner to change it. Windows are titled after their server, e.g. `CEDAR - Raylith`.

### What's on the server

Two folders, the same on every server, with nothing to set up. `~/.raylith` is about Raylith; `.raylith` in the project is about the project:

```
~/.raylith/                 only your login can open it
├── README                  says what this is
├── raylithd                the helper: one copy for all projects (about 7.5 MB)
├── install-codex.sh        what Install Codex runs, on a server without it
└── projects/
    └── srv+site/           /srv/site
        ├── folder          the project's folder
        ├── daemon.json     the running helper's port and token
        ├── daemon.log      how the helper is doing (cut at 512 KB)
        ├── open.json       conversations to reopen
        └── conversations/  those Codex took part in (up to 50 MB, for 90 days)

/srv/site/.raylith/         in the project, on its own disk
├── README                  says what this is
└── ann/                    one per login that used it
    ├── activity.log        what ann did to the project through Raylith (cut at 512 KB)
    ├── trash/              what ann deleted in Raylith; only ann can open it
    └── attachments/        what ann attached to conversations; only ann can open it
```

- **Why the helper isn't in the project:** its token is as good as a shell as your login, and a site's owner and permissions are often reset by scripts. Nothing in the project's `.raylith` is run or trusted.
- **Why the rest isn't in your home folder:** it can get big, and home folders are often on a small system partition.
- **What's in the activity log:** a line for each file saved, created, renamed, deleted, uploaded or attached, each commit and push, each file an agent changed (once a turn) and how many commands it ran, and when you connected, sent the agent a message or opened a terminal. Never what's in a file, a message or a command, as those can hold passwords, and not what's typed in a terminal. Its owner and the project's group can read it; its owner can also change it, so it's a record, not proof.
- **Several people:** each login has its own helper, token and conversations, also on the same project. People who share a login share all of it.
- **It guards itself.** `~/.raylith` is checked on every connect and every second while raylithd runs. If its permissions were loosened they're put back, and logged. If other accounts could have read the token, or the folder was replaced or given to another account, raylithd stops, which ends what's running in it, and the window says why; the next connect has a new token.
- **The program is the one the app shipped:** its SHA-256 is checked when you connect and again right before it starts, so one that somebody swapped in is replaced, never run.
- **Older versions** (up to 26.53.18) ran from the project's `.raylith`. The first connect to each project moves what you deleted and attached to your folder there and removes the rest, or a later one if something is still running from it. What your login isn't allowed to remove stays, and `daemon.log` says so.
- **To remove Raylith** from a server, stop raylithd and delete both.

The explorer shows the project's `.raylith` like any folder, and the activity log refreshes as it's written. Searching for a file doesn't look in it, so what you deleted doesn't turn up. What's in it can't be deleted from the explorer: that's where deletes go.

On your own computer raylithd ends with the window, and trash and the like are in the project's `.raylith`.

### The window

The conversation with the agent leads: it's the first tab, and files, diffs and more conversations open in tabs beside it. On the left, **Files** and **Changes**; below, the terminal (`` Ctrl+` ``); along the bottom, the status bar. Panel sizes are remembered for new windows, and Raylith opens where its window last was, at the size it had (or in full screen). It always fits the monitor: on a smaller one it's made smaller, and if the monitor it was on is gone, it opens in the middle of the main one.

- **Tabs** stack like a deck: the one in front stands on top. Drag one to reorder; pull it off the bar for a window of its own (or right-click, **Move to New Window**), or drop it on another window's bar on the same project. Unsaved edits and half-written messages go along. Double-click a tab's title to rename it: a conversation (kept the way Claude Code keeps its names, so `claude --resume` shows it too), a file on disk, or a new document. Close with ×, and the next tab's × slides under the pointer so you can close several in a row; right-click for Close, Close Others and Close All.
- **The + after the last tab** opens a new conversation, as does a double-click on the empty bar; right-click either for **New Agent**, **New Claude**, **New Codex** or **New Document** (whose first save asks for its path, folders made as needed).
- **Files that aren't text** open in a preview tab: pictures (PNG, JPEG, GIF, WebP, SVG, BMP, TIFF, ICO, up to 64 MB) fitted or at their own size, reloading when they change. Video, audio, PDFs and other binaries get **Open in its app**, which copies the file to this computer (`Raylith/open/` in its cache) and opens it there.
- **Terminals side by side.** The button at the right of the terminal's header opens another beside the ones there, as many as fit; drag the line between two to share out the room, and close one with its ×. Each goes by the name its shell or program gives it. What Raylith runs itself (an installer, a sign-in) goes to the one you used last.
- **`open` in a terminal** on a server shows a file or folder in the window, wherever it is on the disk: `open /tmp/project/image1.jpg`. A file opens in a tab, to edit and save where it is. A folder of the project shows in the explorer; any other gets a window of its own, and a `.raylith` like every folder Raylith is used on. On this computer, and in zsh on a server that's a Mac, `open` stays the system's own.
- **`attach` in a terminal** on a server gives a file or folder to the agent, wherever it is on the disk: `attach /tmp/project/image1.jpg`. It goes with your next message, as a chip over the message box (× takes it off), and the keyboard stays in the terminal.
- **The status bar**, left to right: the server (its color; click to recolor) and its system, such as `linux`, the branch and changed files, then the cursor's line and column, the file's language, conversations working or waiting for you, the conversation's model, mode and context, your plan's usage (the fullest limit; click for all of them and when they reset; amber at 80%, red at 95%), and the Claude Code version and plan. Usage comes from Claude Code's `/usage`, which uses none of your limit, refreshed after turns and every 5 minutes. With Codex on screen, the corner shows Codex and its ChatGPT plan limits instead.
- **The menu bar** has everything Raylith does: files and tabs, the explorer's selection, editing, what's shown, the conversation (who it talks to, its model and permission mode), git, the terminal and windows. An item is grey while it can't be done. On macOS it's at the top of the screen, on Linux and Windows in the top bar. Some shortcuts (macOS / Linux and Windows): new agent ⌘T / Ctrl+Shift+T, new document ⌘N / Ctrl+Alt+N, a tab by number ⌘1–9 / Alt+1–9, hide the explorer ⌘B / Ctrl+Shift+B, Files ⌘⇧E / Ctrl+Shift+E, Changes Ctrl+Shift+G, conversations ⌘⇧L / Ctrl+Shift+L, the next agent waiting for you ⌘⇧A / Ctrl+Shift+A.
- **The top bar** has Disconnect (the house: back to the hosts), New window and Settings (the gear; ⌘, / Ctrl+,). On Linux and Windows it replaces the system title bar, with its own window buttons.

### Working with an agent

- **Several conversations at once**, each its own process on the host. Clicking the title opens a menu that starts a new one and lists the open ones (a spinner for working, a dot for waiting for you) and **past conversations** in this folder, with either agent: from Claude Code's own session files, and for those Codex took part in, from what raylithd wrote down. Closing a tab leaves its conversation running.
- **You see where it is.** The strip under the tabs says what the agent is doing ("Running cargo test"), and the message box has a spinner and how long it's been at it. The conversation glides along as messages come in and fades out where it goes on behind the box. An answer stops moving once its first line is at the top, so you can read it from the start while the rest is written. Scroll up and it stays put; **Jump to current** takes you back.
- **It sees what you see.** The file you last looked at and your selection in it go with your message, and so do files you select in the tree (chips above the box; click one to stop sharing it). `@` completes project files and folders. **Attach** under the box opens a file browser for files on this computer, or drop them on the conversation: each is an "attached" chip (× takes it off). Images go in the message, anything else is uploaded to the project's `.raylith` and the agent is told where. Messages, thinking, warnings and what commands said can be selected and copied; errors also have a copy button. `Cmd/Ctrl+L` brings the tree's selection or the terminal's along.
- **Permission prompts are cards**: Allow or Deny, with the command or the edit in them.
- **Plans and questions.** A plan arrives as a card: approve it into editing (automatic or with prompts) or keep planning with feedback. Multiple-choice questions are buttons.
- **The answer stands out.** The final message of each turn has a border in the server's color.
- **Tools at a glance.** Shell commands look like the terminal, dark with a `$` and the terminal's colors; click one to see all of it and what it said. That opens them all, in every conversation and from then on, until you fold one with the caret at its end. One that fails opens by itself. Edits show the lines that went and came, with how many of each; click one to fold it, and they all fold and stay that way until you open one. Thinking streams in; click its first line to fold it to the word "Thinking", and all of them fold, in every conversation and from then on, until you open one again. Code in a reply looks like the terminal too, with a button that copies it; a block of commands has another that puts it at the terminal's prompt, where Enter runs it (in another terminal if that one is busy). Your messages and the agent's replies are rounded cards; thinking and tool cards are square. What the agent says is the brightest; its other tools are a shade darker, and its thinking darker still.
- **Back to what you asked.** "↑ Prompt" over the conversation puts your last prompt at the top, again the one before it; ↓ goes on to the next, then the end.
- **Mode, model and context.** Dropdowns under the box show the current permission mode and model and change them live; the meter shows how full the context is.

### Switching agents

A conversation isn't tied to the agent it began with. Between two turns, pick one of the other agent's models in the model menu, or change **Agent** beside it: the same conversation goes on with the other one, in the same folder. Have one build and the other check, or carry on when one plan's limit is reached. Switch back whenever you like.

- **The one taking over is told** what happened since it last took part, with your next message: what you asked, what was said, the tools used and what came out of them, shortened, up to 48 KB with the oldest left out first.
- **Each keeps its own** thread, model, mode, sign-in and plan. The menus and the usage in the status bar are those of the agent in front.
- **Start with either:** **Agent** under the box, **New Claude** or **New Codex** from the tab bar, or the default in the settings, for every host or one.
- **After a switch** the conversation can't be rewound. Closed, it's in the list of past ones and opens again whole.

### Claude Code

- **Refusing with a reason, and changing an edit.** "Tell Claude instead…" on a permission card denies with your own words. In **Ask** mode, **Review & edit…** opens an edit side by side, to change before **Accept**, or **Reject**.
- **Rewind.** Hover one of your messages: restore the code (Claude Code's checkpoints), the conversation (forked at that point), or both; the message returns to the box.
- **Suggested next message.** After a reply, Claude Code may suggest what you'd say next: it shows faintly in the empty message box, and Tab puts it there to change or send, with the cursor after it. (Usually from the second reply on, with a Claude Code recent enough to have `--prompt-suggestions`; not for Codex.)
- **Slash commands.** `/` lists Claude Code's commands on this host (built-ins, your `.claude/commands`, skills, plugins). Raylith runs `/clear`, `/resume`, `/model opus|sonnet|haiku|default`, `/plan`, `/help` and `/login` itself, and `/doctor` in the terminal; the rest (`/compact`, `/context`, `/usage`, `/init`, …) go to Claude.
- **Install in one click.** On a host without Claude Code, **Install Claude Code** runs Anthropic's installer in the terminal (into your home folder, no sudo), then signs you in with your subscription. A host signed in with an API key gets a warning.
- **Signing in without the terminal.** Raylith opens Claude's page in your browser and shows a box for the code it gives you (`claude auth login --claudeai` runs on the host; on this computer it usually needs no code). The same goes for GitHub, whose one-time code is copied for you, and for GitLab, whose page makes a token to paste. `/login`, or **Sign in** on the error when a login has run out, starts it again. Only the site's own pages are ever opened. Codex's page opens the same way, its code copied, with your first message.

### Codex

raylithd runs [codex-acp](https://github.com/agentclientprotocol/codex-acp) and speaks the [Agent Client Protocol](https://agentclientprotocol.com) to it, turning what Codex sends into the same messages Claude's are drawn from, so thinking, tools, diffs, permission prompts, the to-do list, Stop and running on after you disconnect all work the same.

- **Install:** **Install Codex** writes `~/.raylith/install-codex.sh` (on your own computer, `~/.local/share/raylith/`) and runs it in the terminal: codex-acp (about 390 MB, Codex included), plus Node in `~/.local/share/raylith-node` (about 200 MB, checksum-verified) if the host has no npm. There's no Codex for FreeBSD. By hand:
  ```sh
  npm install --prefix ~/.local/share/codex-acp --ignore-scripts @agentclientprotocol/codex-acp
  ln -s ~/.local/share/codex-acp/node_modules/.bin/codex-acp ~/.local/bin/codex-acp
  ```
  or pass `-codex /path/to/codex-acp` to raylithd.
- **Sign-in:** `OPENAI_API_KEY` or `CODEX_API_KEY` in raylithd's environment, else ChatGPT (a browser here; on a host, a page that opens in your browser and a one-time code, copied and shown in the conversation). It's kept in the host's `~/.codex`.
- **Files:** each file in a patch has its own row, with all of its changes. A picture Codex draws or looks at shows in the conversation (Claude's too), and a click opens it in a tab. Codex saves the ones it draws in the host's `~/.codex/generated_images`; ask it to copy one into the project to keep it there. A link to a file in an answer opens it at its line.
- **Not there for Codex:** rewind, editing a change before allowing it, a reason with a refusal, and messages while it works.

### Files and git

- **Not sent, or not picked up yet.** A message that's slow to reach the server is a dashed outline marked **Sending…**. With **Show when a message is waiting** on in the settings (**Look**) (it starts off), every message is one from the moment you press Send, and says it's waiting for Claude (or Codex) until the agent has picked it up. One that didn't arrive stays above the box with why, to send again or edit. Close the window, quit or lose the connection, and what you hadn't sent is there when you open the project again, with what was attached. It's kept on this computer (`drafts/` beside the settings, readable by you alone, for 90 days), never on the server. Closing a conversation's tab keeps it for when you open that conversation again; a new conversation's goes with its tab.
- **Links.** A symlink has an arrow on its icon (a red cross when what it leads to isn't there) and opens like anything else, in the project or not. Saving writes what it leads to; renaming and deleting are the link's own. A file outside the project isn't watched for changes.
- **Files.** A click selects (and shares the selection with your next message), another lets go, Shift extends, Cmd/Ctrl adds or removes; double-click or Enter opens. Open folders show indent guides. Right-click for **Open**, **Inspect** (size, lines, encoding, dates, permissions, symlink target, git status, last commit), **Copy Path** and **Copy Relative Path**, **Show in Finder** (File Explorer on Windows; projects on this computer), **Rename…** (F2), **Duplicate** (a copy beside it, named as Finder names them: `name copy.ext`, then `name copy 2.ext`; folders whole), **New File…**, **New Folder…** and **Delete** (Cmd+Backspace). Delete moves things to `trash/<time>/` in the project's `.raylith`.
- **Uploads.** Drop files from your computer onto the tree to upload them: onto a folder, a file (its folder) or empty space (the project). Folders keep their structure, large files go up in 1 MB pieces with progress, and Raylith asks once before replacing anything.
- **Live files.** Files changed on disk reload in their tabs; a tab with unsaved edits gets a ⚠ instead, and saving asks before overwriting.
- **A lost connection.** The window says so, with **Reconnect** and **Back to hosts**. Reconnect connects to the same folder again in the same window, asking for your PIN or key if ssh does. Your tabs, terminals, unsent messages and unsaved changes come back; a file that changed on the server meanwhile is marked, and saving it asks first. If it can't connect, it says why, and the window stays as it is.
- **Unsaved files.** Closing a window, disconnecting or quitting asks first when files have unsaved changes. Quitting asks once for every window, naming the files.
- **Which repository.** The folder you opened, if it's in one. If it only holds repositories (a folder of sites, say), Changes shows the one last committed to, and a list at the top chooses between several. They're looked for three folders down, skipping hidden folders and installed packages. If git won't read one, Changes says why.
- **Commit**, at the top of Changes: a box for the message, and a tick on each changed file (all ticked; untick any to leave it out). **Commit & Push** (with a remote) or **Commit** commits exactly the ticked files, even if others were staged in a terminal; the first push sets the branch's upstream. With nothing to commit but commits not yet pushed, the button is **Push N commits**. Git's hooks run as usual. On a host where git has no name and email, the box asks for them (kept in that repository's settings); left empty, your signed-in GitHub account's private address is used, else your GitLab one's.
- **Changes** lists what differs from the last commit. Click a text file for a diff that follows your edits (**Edit file** opens it), a picture for before and after side by side, any other file for a card saying it changed and its size; or revert it. **History**, below, is every branch's commits as a graph with branch and tag labels; click a commit for its message and files, and a file for what it changed.
- **Where it lives.** Above the changes, a project on GitHub or GitLab shows its name, opening it in the browser; one on a git server of its own shows the address its pushes go to. A project with no remote gets three ways to give it one:
  - **Publish to GitHub…** or **Publish to GitLab…**: a name, Private or Public, and Raylith makes the repository, a first commit (showing what it would upload first; `.env` files, keys, `node_modules` and oversized files are left out and added to `.gitignore` unless you tick them back), creates the GitHub repository or GitLab project and pushes. GitHub goes through `gh` on the host, GitLab through `glab` (GitLab.com, or the server set by `GITLAB_HOST` or glab's own default), each offered to install in the terminal and to sign in from a card in Changes; signing in also sets git up to push over HTTPS.
  - **Add a remote…**: any git server's address (`https://…`, `ssh://…`, `user@host:path`) or a folder on the host, added as `origin` (the folder made an empty repository if you like), so Commit & Push sends commits there with your own git and ssh setup.

### Settings

The gear (⌘, / Ctrl+,) opens a sheet with a tab for each subject. Beside them all a small window acts out what you've picked, as you pick it. Tab goes through the choices, Enter picks one, Escape closes the sheet.

- **Agents:** who a new conversation starts with, and that agent's model and how much it may do without asking. The other agent's are folded below, for when you switch.
- **When you leave:** what happens to work that's still running, and how long the server stays ready (below).
- **Look:** this server's color, the one new servers get, and whether messages waiting for the agent say so (off to start with).
- **Git:** where this project lives, and what new repositories start with (private or public, the first branch's name). On GitHub or GitLab: the repository, remote, branch and account, with links to pull or merge requests, issues and Actions or pipelines. On a server of its own: the remote and branch. With none: your GitHub and GitLab accounts and the three ways to give it one.

On the first two, a switch says whose settings you see: **Everywhere**, or **Only on** this server. A server follows everywhere's until you pick something of its own, and **Reset** beside it goes back. An agent the server doesn't have is there but faded. The versions, the app's and the server's helper's, are along the bottom.

They're kept in `settings.json` beside `state.json` (saved folders) in Raylith's config folder; server colors in `colors.json`.

### Leaving and coming back

Close the window, sleep the laptop or lose the network: the daemon keeps running on the host, and so do the agents' turns. Connect again, from either computer, and the window opens as you left it (its tabs in order, the one in front, the terminal, Files or Changes, the open folders), each conversation replayed, including a permission prompt still waiting for you.

The terminals come back too, with what they said and whatever is still running in them. A shell you never typed into isn't kept. A command running in a terminal keeps the daemon up, as an agent's turn does, unless it has said nothing for 24 hours; a shell sitting at its prompt doesn't, so once the idle time is over the daemon stops and the shell with it. (On this computer the daemon, and its terminals, end with the window.)

Two settings decide the rest, everywhere or per server (**When you leave**):

- **Keep the server ready for:** how long the server's helper, raylithd, waits once no window is connected and nothing is running or waiting for you before it exits: no time, 15 minutes up to a week, or always (default 24 hours). Before exiting it notes the conversations it had open (`open.json`), and the next daemon reopens them, idle; the window layout goes with it.
- **Work that's still running:** when you close or disconnect the last window on a project, **Keep going** (default) or **Stop**: questions are turned down and each turn interrupted, so the agent ends its commands.

The daemon records itself in `daemon.json` (pid, port, token, build, busy; mode 0600) so windows find and reuse it. A newer build replaces it only while it's idle. Replacing it ends any shell sitting at its prompt.

**It cleans up after itself.** A new version replaces the old program, so there's only ever one. Claude Code keeps every version it installs (~300 MB each); raylithd removes old ones from `~/.local/share/claude/versions`, keeping the one in use, anything newer and anything running (`-keep-claude-versions` turns this off). It empties the trash of deletes older than 30 days and of whatever doesn't fit in 200 MB counting from the newest, always keeping the last 24 hours (`-trash-days`, `-trash-mb`; 0 means no limit). Files you attached go after 90 days (they're copies), and so does what `~/.raylith` has on a project nobody opened for that long. It does this for all your projects on the server, whichever one you open.

## Requirements

- **On the host:** `git`, `gzip`, and `curl` or `wget`. Raylith installs raylithd itself, and Claude Code, Codex and the GitHub or GitLab CLI in one click if they're missing (GitLab's has no official Debian or Ubuntu package: the card links its install page).
- **On your computer:** `ssh` (built into macOS, Linux and Windows 10+), OpenSSH 8.4+ for ssh's prompts in Raylith's window. Raylith runs the same `ssh` your terminal does (it reads your login shell's PATH). On macOS, hardware security keys (`id_ed25519_sk`) need Homebrew's OpenSSH (`brew install openssh`); the built-in one can't use them.
- **To build:** Go 1.22+ and Rust through rustup (the toolchain is pinned in `rust-toolchain.toml`). On Linux, GPUI also needs the usual X11/Wayland and Vulkan development packages.

## Build, run and test

```bash
cargo xtask daemon      # raylithd: this computer's, plus gzipped builds for hosts in dist/daemon/
cd native && cargo run  # run the app (shows its version as "dev")
cargo xtask build       # a numbered release: Raylith Editor.app + .dmg on macOS, a setup.exe on Windows, a .tar.gz elsewhere
cargo xtask release     # puts that build on GitHub with the Linux and Windows ones (once it's committed and pushed)
cargo xtask release-key # the key releases are signed with: create, export FILE, import FILE
```

`cargo xtask daemon` cross-builds raylithd (`CGO_ENABLED=0`) for Linux, macOS, FreeBSD and Windows on amd64 and arm64.

A release holds no paths from the computer it's built on: they're cut from the compiler's output, and the build fails if your home folder is still named in the app or in raylithd.

**Linux and Windows.** GitHub builds them (`.github/workflows/builds.yml`) when a new `VERSION` is pushed, installs each build and opens it (`scripts/ci/`). `cargo xtask release` waits for them, so a release has every system's build from the start. Go has to be the version in `daemon/go.mod`: raylithd is then the same file whichever computer built it, and hosts aren't reinstalled for nothing. On Windows, `cargo xtask build` needs [Inno Setup 6](https://jrsoftware.org/isinfo.php).

**Signing.** `cargo xtask release` signs the release's checksums with Raylith's release key, from the login Keychain of the Mac it's run on; `install.sh` and `install.ps1` have the public half, and neither they nor the app install anything that isn't signed. To release from another Mac, `export` the key there and `import` it here. Keep a backup: without the key, no installed Raylith can update itself again. (A fork needs its own key, and its own repository in `install.sh`, `install.ps1` and `native/src/updates.rs`.)

**Versions** are `vYY.WW.NN`: ISO year, ISO week, and the build that week, counting up with every successful `cargo xtask build` and starting again at 01 each week. The last one is kept in `VERSION` (written only when a release build succeeds); `cargo xtask version` prints the next; `cargo xtask build --debug` makes a test build without writing it.

**Tests:**

```bash
cd native && cargo test             # unit tests, and the design rules (design_tests.rs)
cargo test -- --include-ignored     # plus headless UI tests against a real raylithd in a temporary repo (run cargo xtask daemon first)
cargo test shots -- --ignored       # pictures of windows, rendered off screen, in native/target/shots
RAYLITH_WIRE_HOST=myhost RAYLITH_WIRE_ROOT=~/code/x cargo test -- --ignored   # the same over ssh
cd daemon && go test ./...
```

UI tests run headless: nothing opens on your screen.

## Layout

| Path | What |
|---|---|
| `daemon/` | raylithd. `server.go` (WebSocket RPC), `state.go` (daemon.json, idle exit), `layout.go` (the window's layout), `reopen.go` (conversations across restarts); files: `fs.go`, `fsbytes.go`, `find.go`, `inspect.go`, `duplicate.go`, `watch.go`, `upload.go`, `trashgc.go`; `term.go` (terminals; `termhistory.go` what's replayed); `git.go`, `commit.go`, `github.go`, `forge.go` (GitLab, other remotes); Claude: `agent.go`, `sessions.go`, `titles.go`, `claude.go`, `claudeprune.go`; Codex: `acp.go`, `codex.go`, `codexstream.go`, `codexoptions.go`, `codexlimits.go`, `codexinstall.go`; `login.go` (signing in to Claude, GitHub and GitLab); `switch.go` (handing a conversation between agents), `conversations.go` (keeping those Codex took part in) |
| `native/src/` | The app. `main.rs` (windows), `connect.rs` (hosts and folders), `workspace.rs` (the window; `workspace/tabs.rs` tab bar and dragging, `carry.rs` tabs between windows, `naming.rs` renaming, `prefs.rs` the settings sheet and `miniature.rs` the small window beside it, `layout.rs` restoring the window, `leave.rs` leaving a server, `again.rs` reconnecting, `shells.rs` the terminals), `agent.rs` (a conversation; `agent/attach.rs` what goes along with a message, `agent/codex.rs`, `agent/models.rs`, `agent/working.rs` what says it's working, `agent/edits.rs` edits, `agent/pictures.rs` pictures, `agent/links.rs` links to files, `agent/code.rs` code in a reply, `agent/follow.rs` keeping to the end, `agent/prompts.rs` going back to your prompts), `review.rs` (edit review), `files.rs`, `upload.rs`, `inspect.rs`, `terminal.rs` (alacritty_terminal), `ssh.rs` (SSH-only hosts), `scrollbars.rs`, `git.rs`, `diffview.rs`, `preview.rs`, `settings.rs`, `store.rs` (saved folders), `servers.rs` (server colors), `signin.rs` (the sign-in card), `rpc.rs`, `theme.rs` (Azule), `buttons.rs` (every button), `seam.rs`, `motion.rs` (animation, stacked tabs), `popup.rs` (menus Raylith draws), `menus.rs` (the menu bar), `workspace/commands.rs` (what its items do), `wheel.rs`, `icons.rs`, `design_tests.rs`, `testkit.rs` |
| `crates/raylith-connect/` | ssh and the daemon: `~/.ssh/config` and its includes, installing raylithd, starting or reattaching to it, port forwarding, ssh's prompts (askpass), your login shell's PATH |
| `install.sh`, `install.ps1` | install the newest release on a Mac or Linux, and on Windows, or update to it |
| `xtask/` | `cargo xtask`: daemon builds, numbered app builds and bundles (`raylith.iss`, the Windows setup), releases |
| `scripts/` | `site/` the website's pictures and the guide; `ci/` what GitHub does with each Linux and Windows build |
| `docs/` | the website (`index.html`, `assets/`, and `guide/`, made from `scripts/site/guide/`; how to change it is in `scripts/site/README.md`); `design.md`, the rules the interface follows (read it before changing how anything looks); `vscode-extensions.md`, older notes on VS Code extensions Raylith could learn from |

## Keys

`Cmd/Ctrl+S` save · `Cmd/Ctrl+W` close tab · `Ctrl+Tab` / `Ctrl+Shift+Tab` next / previous tab · `Cmd/Ctrl+L` to the agent, with the tree's or terminal's selection · `` Ctrl+` `` terminal · `Cmd/Ctrl+,` settings · `Cmd/Ctrl+Shift+N` new window · `Cmd/Ctrl+Q` quit · Enter send, Shift+Enter new line · `Option+↑` / `↓` (`Alt+Up` / `Down`) your previous / next prompt.

Terminal: `Cmd+C` / `V` / `K` (`Ctrl+Shift+C` / `V` / `K` elsewhere) copy, paste, clear; `Cmd+\` (`Ctrl+Shift+D`) another one beside it. Tree: arrows move, Shift+arrows extend, `Cmd/Ctrl+A` all, Enter open, F2 rename, Delete or `Cmd/Ctrl+Backspace` delete, Escape clear.

## Status

**Working:** connecting over ssh with every kind of prompt; Claude and Codex conversations that outlive the window; the window restored on reconnect; file tree with uploads; editor tabs with live reload and conflict marking; previews; changes, diffs, revert and history; committing and pushing; publishing to GitHub or GitLab, or adding any remote; terminals side by side that outlive the window; settings per server; the status bar with plan usage.

**Not yet:** search across files, language servers, tabs side by side, Windows hosts, and signed, notarized releases. What's planned is in [TODO.md](TODO.md).

## Credits

Raylith was designed and directed by kaioker and built by Claude, Anthropic's AI, working together in Claude Code: the app, the daemon, the build tooling and the icon.

Raylith runs Claude Code and Codex, but it isn't made, endorsed or supported by Anthropic or OpenAI.

## License

Raylith is under the [MIT License](LICENSE). The libraries in it have their own licenses; each build carries their texts in `THIRD_PARTY_NOTICES.txt`, beside Raylith's own (on macOS in the app's `Contents/Resources`). `cargo xtask notices` writes that file to `dist/`.

---

*This README describes Raylith as it is: when a change alters what's here, the same commit updates it.*

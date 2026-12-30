package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
)

// Installing Codex with one click, like Claude Code: the app runs the command
// codex.status gives in the host's terminal and asks again until it's there.
// codex-acp is a Node package that brings OpenAI's Codex with it; where the
// host has no npm, the script fetches Node itself (checked against nodejs.org's
// checksums) into a folder of its own. Nothing goes outside your home folder.

// codexPackage is the codex-acp Raylith was checked against.
const codexPackage = "@agentclientprotocol/codex-acp@2.16.1"

// codexStatus answers codex.status.
type codexStatus struct {
	Installed  bool   `json:"installed"`
	Path       string `json:"path,omitempty"`
	InstallCmd string `json:"installCmd,omitempty"` // to type into this host's shell
	// why it can't be installed here, for a host Codex has no build for
	Unsupported string `json:"unsupported,omitempty"`
}

func registerCodex(s *Server) {
	s.handlers["codex.status"] = func(*Conn, json.RawMessage) (any, error) { return s.agent.codexStatus() }
	s.handlers["codex.options"] = s.agent.handleCodexOptions
}

// codexDirs are where the install puts codex-acp and, if need be, Node.
func codexDirs() (pkg, node string) {
	home, _ := os.UserHomeDir()
	share := filepath.Join(home, ".local", "share")
	return filepath.Join(share, "codex-acp"), filepath.Join(share, "raylith-node")
}

// findCodex finds codex-acp: where -codex says, on the PATH, or where the install put it.
func (a *Agents) findCodex() (string, error) {
	bin, err := findClaude(a.cfg.CodexBin)
	if err == nil || strings.ContainsRune(a.cfg.CodexBin, filepath.Separator) {
		return bin, err
	}
	pkg, _ := codexDirs()
	for _, name := range []string{a.cfg.CodexBin, a.cfg.CodexBin + ".cmd"} {
		c := filepath.Join(pkg, "node_modules", ".bin", name)
		if st, e := os.Stat(c); e == nil && !st.IsDir() {
			return c, nil
		}
	}
	return "", err
}

func (a *Agents) codexStatus() (codexStatus, error) {
	if why := codexUnsupported(runtime.GOOS, runtime.GOARCH); why != "" {
		return codexStatus{Unsupported: why}, nil
	}
	if bin, err := a.findCodex(); err == nil && hasNode() {
		return codexStatus{Installed: true, Path: bin}, nil
	}
	if runtime.GOOS == "windows" {
		return codexStatus{InstallCmd: codexInstallWindows()}, nil
	}
	script, err := writeCodexInstaller(a.srv.own)
	if err != nil {
		return codexStatus{}, err
	}
	return codexStatus{InstallCmd: "sh " + shellQuote(script)}, nil
}

// codexUnsupported says why Codex can't run on this kind of host, or "".
func codexUnsupported(goos, goarch string) string {
	switch {
	case goos != "darwin" && goos != "linux" && goos != "windows":
		return "OpenAI makes no Codex for " + goos + ", so it can't run on this host."
	case goarch != "amd64" && goarch != "arm64":
		return "OpenAI makes no Codex for " + goarch + " machines, so it can't run on this host."
	}
	return ""
}

// hasNode says whether codex-acp, a Node program, has a Node to run on.
func hasNode() bool {
	if _, err := exec.LookPath("node"); err == nil {
		return true
	}
	_, node := codexDirs()
	_, err := os.Stat(filepath.Join(node, "bin", "node"))
	return err == nil
}

// withCodexNode puts the install's own Node on a PATH, if it has one.
func withCodexNode(env []string) []string {
	_, node := codexDirs()
	nodeBin := filepath.Join(node, "bin")
	if _, err := os.Stat(nodeBin); err != nil {
		return env
	}
	for i, kv := range env {
		if p, ok := strings.CutPrefix(kv, "PATH="); ok {
			env[i] = "PATH=" + mergePath(nodeBin, p)
			return env
		}
	}
	return append(env, "PATH="+nodeBin)
}

// writeCodexInstaller writes the install script where it can be read before it runs.
// On a host that's in ~/.raylith, with all that's Raylith's (own is a project's folder there).
func writeCodexInstaller(own string) (string, error) {
	pkg, node := codexDirs()
	dir := filepath.Join(filepath.Dir(pkg), "raylith")
	if projects := filepath.Dir(own); filepath.Base(projects) == "projects" {
		dir = filepath.Dir(projects)
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	path := filepath.Join(dir, "install-codex.sh")
	if err := os.WriteFile(path, []byte(codexInstaller(runtime.GOOS, runtime.GOARCH, pkg, node)), 0o644); err != nil {
		return "", err
	}
	return path, nil
}

// dropOldInstaller removes it from where versions up to 26.53.19 had it on a host.
func dropOldInstaller() {
	pkg, _ := codexDirs()
	dir := filepath.Join(filepath.Dir(pkg), "raylith")
	os.Remove(filepath.Join(dir, "install-codex.sh"))
	os.Remove(dir) // when empty
}

// codexInstaller is the script, for a host of this kind.
func codexInstaller(goos, goarch, pkg, node string) string {
	arch := map[string]string{"amd64": "x64", "arm64": "arm64"}[goarch]
	return fmt.Sprintf(`#!/bin/sh
# Installs Codex for Raylith: %[1]s (OpenAI's Codex behind the
# Agent Client Protocol) into %[2]s, and Node into %[3]s
# if this host has no npm. Nothing goes outside your home folder.
set -eu
dir=%[2]s
node=%[3]s
fetch() { if command -v curl >/dev/null 2>&1; then curl -fsSL "$1"; else wget -qO- "$1"; fi; }
sha() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | awk '{print $1}'; }
if ! command -v npm >/dev/null 2>&1; then
  if [ ! -x "$node/bin/npm" ]; then
    url=https://nodejs.org/dist/latest-v24.x
    sums=$(fetch "$url/SHASUMS256.txt")
    file=$(printf '%%s\n' "$sums" | awk '$2 ~ /^node-v[0-9.]+-%[4]s-%[5]s\.tar\.gz$/ {print $2; exit}')
    want=$(printf '%%s\n' "$sums" | awk -v f="$file" '$2 == f {print $1}')
    [ -n "$file" ] || { echo "No Node.js on nodejs.org for this host; install Node, then try again." >&2; exit 1; }
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    echo "Getting $file (Node.js, which Codex runs on)..."
    fetch "$url/$file" > "$tmp/node.tar.gz"
    [ "$(sha "$tmp/node.tar.gz")" = "$want" ] || { echo "Node's download didn't match its checksum: nothing installed." >&2; exit 1; }
    rm -rf "$node"
    mkdir -p "$node"
    tar -xzf "$tmp/node.tar.gz" -C "$node" --strip-components=1
  fi
  PATH="$node/bin:$PATH"
  export PATH
fi
echo "Installing %[1]s..."
npm install --prefix "$dir" --ignore-scripts --no-audit --no-fund --no-update-notifier %[1]s
mkdir -p "$HOME/.local/bin"
ln -sf "$dir/node_modules/.bin/codex-acp" "$HOME/.local/bin/codex-acp"
echo "Codex is installed. It signs in with your first message."
`, codexPackage, shellQuote(pkg), shellQuote(node), goos, arch)
}

// codexInstallWindows needs Node already: there's no tidy way to fetch it here.
func codexInstallWindows() string {
	pkg, _ := codexDirs()
	return fmt.Sprintf(`if (Get-Command npm -ErrorAction SilentlyContinue) { npm install --prefix '%s' --ignore-scripts --no-audit --no-fund %s } else { 'Codex needs Node.js: install it from nodejs.org, then try again.' }`,
		strings.ReplaceAll(pkg, "'", "''"), codexPackage)
}

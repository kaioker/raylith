package main

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

// adoptLoginPath gives the daemon the PATH of the user's login shell.
//
// Started over `ssh host cmd`, raylithd gets a minimal PATH that usually lacks
// ~/.local/bin, nvm, Homebrew and the like, so `claude` (and tools Claude runs)
// wouldn't be found. Asking the login shell once fixes that for every child.
func adoptLoginPath() {
	if runtime.GOOS == "windows" {
		return
	}
	shell := os.Getenv("SHELL")
	if shell == "" {
		shell = "/bin/sh"
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	// Markers keep anything a profile prints out of the answer.
	out, err := exec.CommandContext(ctx, shell, "-lc", `printf '\n@@path=%s\n' "$PATH"`).Output()
	if err != nil {
		return
	}
	for _, line := range strings.Split(string(out), "\n") {
		if p, ok := strings.CutPrefix(line, "@@path="); ok && p != "" {
			os.Setenv("PATH", mergePath(p, os.Getenv("PATH")))
			return
		}
	}
}

func mergePath(first, second string) string {
	seen := map[string]bool{}
	var out []string
	for _, p := range filepath.SplitList(first + string(os.PathListSeparator) + second) {
		if p != "" && !seen[p] {
			seen[p] = true
			out = append(out, p)
		}
	}
	return strings.Join(out, string(os.PathListSeparator))
}

// findClaude resolves the claude CLI: PATH first, then where its installers put it.
func findClaude(name string) (string, error) {
	p, err := exec.LookPath(name)
	if err == nil || strings.ContainsRune(name, filepath.Separator) {
		return p, err
	}
	home, _ := os.UserHomeDir()
	for _, c := range []string{
		filepath.Join(home, ".local", "bin", name),
		filepath.Join(home, ".claude", "local", name),
		filepath.Join(home, ".npm-global", "bin", name),
		"/opt/homebrew/bin/" + name,
		"/usr/local/bin/" + name,
	} {
		if st, e := os.Stat(c); e == nil && !st.IsDir() && st.Mode()&0o111 != 0 {
			return c, nil
		}
	}
	return "", err
}

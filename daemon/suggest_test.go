//go:build !windows

package main

import (
	"os"
	"path/filepath"
	"testing"
)

// A Claude Code without the option would refuse to start with it.
func TestSuggestsOnlyWhereClaudeCan(t *testing.T) {
	dir := t.TempDir()
	a := NewAgents(&Server{root: dir}, AgentConfig{})
	for name, c := range map[string]struct {
		script string
		want   bool
	}{
		"new":    {"echo '  --prompt-suggestions [value]  Turn on'", true},
		"old":    {"echo '  --model <model>'", false},
		"broken": {"echo '  --prompt-suggestions'; exit 1", false},
	} {
		bin, asked := filepath.Join(dir, name), filepath.Join(dir, name+".asked")
		os.WriteFile(bin, []byte("#!/bin/sh\necho x >> '"+asked+"'\n"+c.script+"\n"), 0o755)
		if got := a.suggests(bin); got != c.want {
			t.Errorf("%s: %v", name, got)
		}
		a.suggests(bin)
		if b, _ := os.ReadFile(asked); name != "broken" && len(b) != 2 {
			t.Errorf("%s was asked %d times", name, len(b)/2)
		}
	}
}

func TestRaylithFolderIsPrivate(t *testing.T) {
	made, older := filepath.Join(t.TempDir(), ".raylith"), filepath.Join(t.TempDir(), ".raylith")
	os.Mkdir(older, 0o755) // as older versions made it
	for _, dir := range []string{made, older} {
		if err := ensureRaylithDir(dir); err != nil {
			t.Fatal(err)
		}
		if st, _ := os.Stat(dir); st.Mode().Perm() != 0o700 {
			t.Errorf("%v", st.Mode())
		}
	}
}

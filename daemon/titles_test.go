package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestCleanTitle(t *testing.T) {
	if got := cleanTitle("  fix\n the   build \t"); got != "fix the build" {
		t.Fatalf("got %q", got)
	}
	if got := cleanTitle(strings.Repeat("é", 300)); len([]rune(got)) != maxTitleRunes {
		t.Fatalf("not cut to %d runes: %d", maxTitleRunes, len([]rune(got)))
	}
}

func TestTitleRoundTrip(t *testing.T) {
	path := filepath.Join(t.TempDir(), "abc.jsonl")
	// appending never creates Claude Code's file
	if appendTitle(path, "abc", "x") == nil {
		t.Fatal("created a session file")
	}
	body := `{"type":"user","message":{"role":"user","content":"hi"},"uuid":"1"}` + "\n"
	if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := lastCustomTitle(path); got != "" {
		t.Fatalf("a name before any: %q", got)
	}
	for _, n := range []string{"First name", "Second name"} {
		if err := appendTitle(path, "abc", n); err != nil {
			t.Fatal(err)
		}
	}
	if got := lastCustomTitle(path); got != "Second name" {
		t.Fatalf("newest name: got %q", got)
	}
	// the conversation itself still loads, the name lines ignored
	history, first, _, _ := loadTranscript(path, "s1")
	if len(history) != 1 || first != "hi" {
		t.Fatalf("transcript: %d events, title %q", len(history), first)
	}
}

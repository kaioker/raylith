package main

import (
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

func TestPruneClaudeVersions(t *testing.T) {
	tmp := t.TempDir()
	versions := filepath.Join(tmp, "share", "claude", "versions")
	os.MkdirAll(versions, 0o755)
	for _, v := range []string{"2.1.9", "2.1.300", "2.1.310", "2.1.316", "2.1.320", "notes.txt"} {
		os.WriteFile(filepath.Join(versions, v), make([]byte, 1000), 0o755)
	}
	bin := filepath.Join(tmp, "bin", "claude")
	os.MkdirAll(filepath.Dir(bin), 0o755)
	os.Symlink(filepath.Join(versions, "2.1.316"), bin)
	t.Setenv("XDG_STATE_HOME", filepath.Join(tmp, "state"))
	os.MkdirAll(filepath.Join(tmp, "state", "claude", "locks"), 0o755)
	os.WriteFile(filepath.Join(tmp, "state", "claude", "locks", "2.1.300.lock"), nil, 0o644)

	removed, freed := pruneClaudeVersions(bin)
	// 2.1.316 in use, 2.1.320 newer, 2.1.300 locked, notes.txt not a version
	if want := []string{"2.1.310", "2.1.9"}; !reflect.DeepEqual(removed, want) || freed != 2000 {
		t.Fatalf("removed %v (%d bytes), want %v", removed, freed, want)
	}
	left, _ := os.ReadDir(versions)
	if len(left) != 4 {
		t.Fatalf("%d left", len(left))
	}

	// not a native install: nothing happens
	plain := filepath.Join(tmp, "claude-npm")
	os.WriteFile(plain, nil, 0o755)
	if r, _ := pruneClaudeVersions(plain); r != nil {
		t.Fatalf("pruned next to a non-native install: %v", r)
	}
}

//go:build !windows

package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// .raylith is in the file tree like any folder, but what's in it isn't searched, and
// only what can change under your eyes is watched.
func TestRaylithFolderIsSeen(t *testing.T) {
	root, _ := filepath.EvalSymlinks(t.TempDir())
	for _, f := range []string{"page.php", ".raylith/ann/activity.log", ".raylith/ann/trash/1/page.php"} {
		os.MkdirAll(filepath.Dir(filepath.Join(root, f)), 0o755)
		os.WriteFile(filepath.Join(root, f), nil, 0o644)
	}
	s := NewServer(root, "t", AgentConfig{})
	for path, want := range map[string]string{"": ".raylith page.php", ".raylith/ann": ".raylith/ann/trash .raylith/ann/activity.log"} {
		raw, _ := json.Marshal(map[string]string{"path": path})
		got, err := s.fsList(nil, raw)
		if err != nil {
			t.Fatal(err)
		}
		names := []string{}
		for _, e := range got.([]entry) {
			names = append(names, e.Path)
		}
		if strings.Join(names, " ") != want {
			t.Errorf("in %q: %v", path, names)
		}
	}
	hits, err := s.fsFind(nil, json.RawMessage(`{"query":"page"}`))
	if found := hits.([]findHit); err != nil || len(found) != 1 || found[0].Path != "page.php" {
		t.Errorf("found %v %v", hits, err)
	}

	w := &Watcher{srv: s}
	depth := func(want int, paths ...string) {
		t.Helper()
		for _, p := range paths {
			if got := w.raylithDepth(filepath.Join(root, p)); got != want {
				t.Errorf("%s: %d, not %d", p, got, want)
			}
		}
	}
	depth(0, "page.php", "trash/x", ".raylith", ".raylith/README", ".raylith/ann", ".raylith/ann/activity.log")
	depth(1, ".raylith/ann/trash", ".raylith/ann/attachments", "sub/.raylith")
	depth(2, ".raylith/ann/trash/1", "sub/.raylith/ann")
	depth(1, ".raylith/trash") // on your own computer
	t.Setenv("HOME", root)
	if !isHome(root) || isHome(filepath.Join(root, ".raylith")) {
		t.Error("doesn't know the home folder")
	}
	w.home = true
	depth(1, ".raylith")
	depth(3, ".raylith/projects/home")
}

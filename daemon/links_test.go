//go:build !windows

package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// A link opens and saves like what it leads to, in the project or not, and stays a link.
func TestLinks(t *testing.T) {
	base, _ := filepath.EvalSymlinks(t.TempDir())
	root, shared := filepath.Join(base, "site"), filepath.Join(base, "shared")
	for _, d := range []string{root, shared} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	os.WriteFile(filepath.Join(shared, "config.php"), []byte("old"), 0o640)
	os.WriteFile(filepath.Join(root, "real.txt"), []byte("old"), 0o644)
	for name, to := range map[string]string{"config.php": "../shared/config.php", "inside.txt": "real.txt", "lib": shared, "broken": "nowhere"} {
		if err := os.Symlink(to, filepath.Join(root, name)); err != nil {
			t.Fatal(err)
		}
	}
	s := NewServer(root, "t", AgentConfig{})
	s.kept = filepath.Join(root, ".raylith", "ann")
	call := func(method string, params any) (any, error) {
		raw, _ := json.Marshal(params)
		return s.handlers[method](nil, raw)
	}
	must := func(method string, params any) any {
		t.Helper()
		got, err := call(method, params)
		if err != nil {
			t.Fatalf("%s %v: %v", method, params, err)
		}
		return got
	}
	path := func(p string) map[string]string { return map[string]string{"path": p} }

	seen := map[string]entry{}
	for _, e := range must("fs.list", path("")).([]entry) {
		seen[e.Name] = e
	}
	if e := seen["lib"]; !e.Dir || e.Link != shared || e.Gone {
		t.Errorf("a linked folder: %+v", e)
	}
	if e := seen["broken"]; e.Dir || e.Link != "nowhere" || !e.Gone {
		t.Errorf("a broken link: %+v", e)
	}
	if e := seen["real.txt"]; e.Link != "" || e.Gone {
		t.Errorf("a plain file: %+v", e)
	}
	if in := must("fs.list", path("lib")).([]entry); len(in) != 1 || in[0].Path != "lib/config.php" {
		t.Errorf("in the linked folder: %+v", in)
	}

	for link, target := range map[string]string{"config.php": filepath.Join(shared, "config.php"), "inside.txt": filepath.Join(root, "real.txt"), "lib/config.php": filepath.Join(shared, "config.php")} {
		before, _ := os.Stat(target)
		if got := must("fs.read", path(link)).(map[string]any); got["content"] == nil {
			t.Errorf("%s doesn't open: %v", link, got)
		}
		must("fs.write", map[string]string{"path": link, "content": "new " + link})
		if b, _ := os.ReadFile(target); string(b) != "new "+link {
			t.Errorf("%s: saved elsewhere than what it leads to: %q", link, b)
		}
		if after, _ := os.Stat(target); after.Mode() != before.Mode() {
			t.Errorf("%s: %v became %v", link, before.Mode(), after.Mode())
		}
	}
	for _, link := range []string{"config.php", "inside.txt", "lib"} {
		if st, err := os.Lstat(filepath.Join(root, link)); err != nil || st.Mode()&os.ModeSymlink == 0 {
			t.Errorf("%s is no link any more", link)
		}
	}
	if _, err := call("fs.write", map[string]string{"path": "broken", "content": "x"}); err == nil || !strings.Contains(err.Error(), "isn't there") {
		t.Errorf("saved to a broken link: %v", err)
	}

	// renaming and deleting are the link's own
	must("fs.rename", map[string]string{"from": "lib", "to": "library"})
	must("fs.trash", map[string][]string{"paths": {"library", "broken"}})
	if _, err := os.Lstat(filepath.Join(root, "library")); !os.IsNotExist(err) {
		t.Errorf("the link's still there: %v", err)
	}
	if _, err := os.Stat(filepath.Join(shared, "config.php")); err != nil {
		t.Errorf("what it led to went too: %v", err)
	}

	os.Symlink(".raylith", filepath.Join(root, "way-in"))
	if _, err := call("fs.trash", map[string][]string{"paths": {"way-in/ann"}}); err == nil {
		t.Error("a link got around .raylith's guard")
	}
	for _, bad := range []string{"../shared/config.php", "lib/../../shared"} {
		if _, err := call("fs.read", path(bad)); err == nil {
			t.Errorf("%s climbed out", bad)
		}
	}
}

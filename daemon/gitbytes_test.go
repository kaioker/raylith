package main

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

func TestGitOriginalBytes(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	git := func(args ...string) {
		t.Helper()
		cmd := exec.Command("git", append([]string{"-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"}, args...)...)
		cmd.Dir = root
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
	}
	pic := []byte{0x89, 'P', 'N', 'G', 0, 1, 2, 0xff}
	git("init", "-q")
	if err := os.WriteFile(filepath.Join(root, "a.png"), pic, 0o644); err != nil {
		t.Fatal(err)
	}
	git("add", ".")
	git("commit", "-qm", "first")
	os.WriteFile(filepath.Join(root, "a.png"), []byte("changed"), 0o644)
	s := &Server{root: root}
	ask := func(path string) map[string]any {
		t.Helper()
		raw, _ := json.Marshal(map[string]any{"path": path})
		v, err := s.gitOriginalBytes(nil, raw)
		if err != nil {
			t.Fatal(err)
		}
		return v.(map[string]any)
	}
	got := ask("a.png")
	b, _ := base64.StdEncoding.DecodeString(got["data"].(string))
	if got["exists"] != true || string(b) != string(pic) || got["size"] != len(pic) {
		t.Fatalf("HEAD's bytes: %v", got)
	}
	if ask("new.png")["exists"] != false {
		t.Fatal("a file HEAD never had")
	}
}

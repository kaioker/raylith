package main

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// A project with a remote: commit two of three changed files, push, and the
// third (staged beforehand) stays out of the commit.
func TestCommitTicksAndPush(t *testing.T) {
	dir := t.TempDir()
	root, remote := filepath.Join(dir, "project"), filepath.Join(dir, "remote.git")
	sh := func(in string, args ...string) string {
		t.Helper()
		cmd := exec.Command("git", args...)
		cmd.Dir = in
		out, err := cmd.CombinedOutput()
		if err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
		return strings.TrimSpace(string(out))
	}
	os.MkdirAll(root, 0o755)
	sh(dir, "init", "--quiet", "--bare", remote)
	sh(root, "init", "--quiet", "-b", "main")
	sh(root, "config", "user.name", "T")
	sh(root, "config", "user.email", "t@example.com")
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a\n"), 0o644)
	os.WriteFile(filepath.Join(root, "c.txt"), []byte("c\n"), 0o644)
	sh(root, "add", "-A")
	sh(root, "commit", "--quiet", "-m", "first")
	s := &Server{root: root}

	// no remote yet: committing works, pushing says why not
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a2\n"), 0o644)
	got := call(t, s.whole().gitCommitChanges, map[string]any{"message": "a again", "paths": []string{"a.txt"}, "push": true})
	if got["hash"] == "" || !strings.Contains(got["pushError"].(string), "no remote") {
		t.Fatalf("got %v", got)
	}

	sh(root, "remote", "add", "origin", remote)
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a3\n"), 0o644)
	os.WriteFile(filepath.Join(root, "b.txt"), []byte("b\n"), 0o644) // new
	os.WriteFile(filepath.Join(root, "c.txt"), []byte("c2\n"), 0o644)
	sh(root, "add", "c.txt") // staged in a terminal, not ticked
	st := call(t, s.whole().gitStatus, nil)
	if st["ahead"].(float64) != -1 || st["remote"] != true {
		t.Fatalf("before the first push: %v", st)
	}
	got = call(t, s.whole().gitCommitChanges, map[string]any{"message": "a and b\n\nwith a body", "paths": []string{"a.txt", "b.txt"}, "push": true})
	if got["pushed"] != "origin/main" {
		t.Fatalf("got %v", got)
	}
	if files := sh(root, "show", "--name-only", "--format=", "HEAD"); files != "a.txt\nb.txt" {
		t.Fatalf("committed %q", files)
	}
	if body := sh(root, "log", "-1", "--format=%B"); body != "a and b\n\nwith a body" {
		t.Fatalf("message %q", body)
	}
	if sh(remote, "rev-parse", "main") != sh(root, "rev-parse", "HEAD") {
		t.Fatal("not on the remote")
	}
	if staged := sh(root, "diff", "--cached", "--name-only"); staged != "c.txt" {
		t.Fatalf("c.txt should still be staged, not committed: %q", staged)
	}
	st = call(t, s.whole().gitStatus, nil)
	if st["ahead"].(float64) != 0 {
		t.Fatalf("after pushing: %v", st)
	}

	// a commit made elsewhere: one ahead, then pushed
	sh(root, "commit", "--quiet", "-m", "c")
	if call(t, s.whole().gitStatus, nil)["ahead"].(float64) != 1 {
		t.Fatal("not one ahead")
	}
	call(t, s.whole().gitPush, nil)
	if call(t, s.whole().gitStatus, nil)["ahead"].(float64) != 0 {
		t.Fatal("still ahead after pushing")
	}

	// a rename lists where it was, so both sides go in one commit
	sh(root, "mv", "b.txt", "d.txt")
	var renamed map[string]any
	for _, c := range call(t, s.whole().gitStatus, nil)["changes"].([]any) {
		renamed = c.(map[string]any)
	}
	if renamed["status"] != "R" || renamed["path"] != "d.txt" || renamed["old"] != "b.txt" {
		t.Fatalf("rename: %v", renamed)
	}
	call(t, s.whole().gitCommitChanges, map[string]any{"message": "rename", "paths": []string{"d.txt", "b.txt"}})
	if left := sh(root, "status", "--porcelain"); left != "" {
		t.Fatalf("left behind: %q", left)
	}

	for _, bad := range []map[string]any{{"message": " ", "paths": []string{"a.txt"}}, {"message": "x", "paths": []string{}}} {
		raw, _ := json.Marshal(bad)
		if _, err := s.whole().gitCommitChanges(nil, raw); err == nil {
			t.Fatalf("%v taken", bad)
		}
	}
}

func call(t *testing.T, h handler, params any) map[string]any {
	t.Helper()
	raw, _ := json.Marshal(params)
	res, err := h(nil, raw)
	if err != nil {
		t.Fatal(err)
	}
	b, _ := json.Marshal(res)
	var m map[string]any
	json.Unmarshal(b, &m)
	return m
}

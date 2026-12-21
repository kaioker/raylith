package main

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func TestDuplicate(t *testing.T) {
	root := t.TempDir()
	root, _ = filepath.EvalSymlinks(root)
	s := &Server{root: root}
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a\n"), 0o640)
	os.WriteFile(filepath.Join(root, ".env"), []byte("X=1\n"), 0o600)
	os.MkdirAll(filepath.Join(root, "dir", "sub"), 0o755)
	os.WriteFile(filepath.Join(root, "dir", "sub", "b.sh"), []byte("echo b\n"), 0o755)
	if runtime.GOOS != "windows" {
		os.Symlink("sub/b.sh", filepath.Join(root, "dir", "link"))
	}

	got := call(t, s.fsDuplicate, map[string]any{"paths": []string{"a.txt", ".env", "dir"}})
	want := []any{"a copy.txt", ".env copy", "dir copy"}
	if len(got["made"].([]any)) != 3 {
		t.Fatalf("made %v", got)
	}
	for i, w := range want {
		if got["made"].([]any)[i] != w {
			t.Fatalf("made %v, want %v", got["made"], want)
		}
	}
	// again: the next free name
	got = call(t, s.fsDuplicate, map[string]any{"paths": []string{"a.txt"}})
	if got["made"].([]any)[0] != "a copy 2.txt" {
		t.Fatalf("second copy: %v", got)
	}
	// the content and permissions came along, the folder whole, the link as a link
	if b, _ := os.ReadFile(filepath.Join(root, "a copy.txt")); string(b) != "a\n" {
		t.Fatalf("content %q", b)
	}
	if fi, _ := os.Stat(filepath.Join(root, "dir copy", "sub", "b.sh")); fi == nil || fi.Mode().Perm() != 0o755 {
		t.Fatalf("folder's file: %v", fi)
	}
	if runtime.GOOS != "windows" {
		if target, err := os.Readlink(filepath.Join(root, "dir copy", "link")); err != nil || target != "sub/b.sh" {
			t.Fatalf("link: %q %v", target, err)
		}
	}
	for _, bad := range []string{"", ".raylith", "missing.txt"} {
		os.MkdirAll(filepath.Join(root, ".raylith"), 0o755)
		raw := []byte(`{"paths":["` + bad + `"]}`)
		if _, err := s.fsDuplicate(nil, raw); err == nil {
			t.Fatalf("%q duplicated", bad)
		}
	}
}

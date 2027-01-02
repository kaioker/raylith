package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
)

// publishing sets up a project and a stand-in glab whose "project" is a bare
// repository on disk. It returns the server, and what arrived there.
func publishing(t *testing.T) (*Server, func() []string) {
	t.Helper()
	if runtime.GOOS == "windows" {
		t.Skip("shell script")
	}
	quietGit(t)
	dir := t.TempDir()
	root, made, fake := filepath.Join(dir, "project"), filepath.Join(dir, "made.git"), filepath.Join(dir, "glab")
	put(t, fake, `#!/bin/sh
case "$*" in
  "api user "*) echo '{"id":7,"username":"ann","name":"Ann"}' ;;
  "api projects "*) git init --quiet --bare "`+made+`" && echo '{"http_url_to_repo":"`+made+`","web_url":"https://gitlab.example.org/ann/app"}' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
`)
	if err := os.Chmod(fake, 0o755); err != nil {
		t.Fatal(err)
	}
	ghBin, glabBin = "/nonexistent/gh", fake
	t.Cleanup(func() { ghBin, glabBin = "gh", "glab" })
	t.Setenv("GITLAB_HOST", "https://gitlab.example.org")
	put(t, filepath.Join(root, "index.php"), "<?php\n")
	return &Server{root: root}, func() []string {
		t.Helper()
		out, err := exec.Command("git", "-C", made, "ls-tree", "-r", "-z", "--name-only", "main").Output()
		if err != nil {
			t.Fatal(err)
		}
		return strings.Split(strings.TrimRight(string(out), "\x00"), "\x00")
	}
}

func put(t *testing.T, file, text string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(file, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

// publish does what the window does: everything it was shown is left out, apart
// from the files in include.
func publish(t *testing.T, s *Server, include ...string) map[string]any {
	t.Helper()
	p := call(t, s.whole().gitPreview, nil)
	exclude := []string{}
	for _, w := range p["warnings"].([]any) {
		if f := w.(map[string]any)["path"].(string); !slices.Contains(include, f) {
			exclude = append(exclude, f)
		}
	}
	call(t, s.whole().gitPublish, map[string]any{"name": "app", "private": true, "forge": "gitlab", "exclude": exclude, "include": include})
	return p
}

// More files that look like keys than the window lists: none of them goes up.
func TestPublishSendsNoUnlistedSecret(t *testing.T) {
	s, sent := publishing(t)
	for i := range 250 {
		put(t, filepath.Join(s.root, "certs", fmt.Sprintf("%03d.pem", i)), "key")
	}
	put(t, filepath.Join(s.root, "web", ".env"), "PASSWORD=x")
	p := publish(t, s)
	if got := sent(); !slices.Equal(got, []string{".gitignore", "index.php"}) {
		t.Errorf("published %d files: %v", len(got), got[:min(6, len(got))])
	}
	if n, more := len(p["warnings"].([]any)), p["more"]; n != 200 || more != 51.0 {
		t.Errorf("listed %d and %v more, want 200 and 51", n, more)
	}
	if _, err := os.Stat(filepath.Join(s.root, "web", ".env")); err != nil {
		t.Errorf("the file itself should stay: %v", err)
	}
}

// What .gitignore can't hold back stays out as well: a file staged before, one a
// deeper .gitignore asks for, and a name with a line break in it.
func TestPublishLeavesOutWhatGitignoreCant(t *testing.T) {
	s, sent := publishing(t)
	put(t, filepath.Join(s.root, ".env"), "PASSWORD=x")
	put(t, filepath.Join(s.root, "node_modules", "a", "index.js"), "1")
	if _, err := s.whole().git("init", "--quiet", "-b", "main"); err != nil {
		t.Fatal(err)
	}
	if _, err := s.whole().git("add", "-A"); err != nil {
		t.Fatal(err)
	}
	put(t, filepath.Join(s.root, ".env"), "PASSWORD=changed since")
	put(t, filepath.Join(s.root, "api", ".gitignore"), "!*.key\n")
	put(t, filepath.Join(s.root, "api", "site.key"), "key")
	put(t, filepath.Join(s.root, "odd\n.pem"), "key")
	publish(t, s)
	if got := sent(); !slices.Equal(got, []string{".gitignore", "api/.gitignore", "index.php"}) {
		t.Errorf("published %q", got)
	}
}

// A file you untick goes up, and only that one.
func TestPublishSendsWhatYouUntick(t *testing.T) {
	s, sent := publishing(t)
	put(t, filepath.Join(s.root, "public.pem"), "a public one")
	put(t, filepath.Join(s.root, "private.pem"), "key")
	publish(t, s, "public.pem")
	if got := sent(); !slices.Equal(got, []string{".gitignore", "index.php", "public.pem"}) {
		t.Errorf("published %q", got)
	}
}

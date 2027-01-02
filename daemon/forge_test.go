package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestRemoteParts(t *testing.T) {
	for in, want := range map[string][2]string{
		"git@github.com:me/app.git":            {"github.com", "me/app"},
		"https://gitlab.com/group/sub/app.git": {"gitlab.com", "group/sub/app"},
		"ssh://git@Git.Example.org:2222/srv/a": {"git.example.org", "srv/a"},
		"deploy@box:repos/site.git":            {"box", "repos/site"},
		"/srv/git/app.git":                     {"", ""},
		"file:///srv/git/app.git":              {"", ""},
	} {
		if h, p := remoteParts(in); h != want[0] || p != want[1] {
			t.Errorf("%s: %q %q, want %q", in, h, p, want)
		}
	}
}

// git with no global or system config, so the tests see only their own
func quietGit(t *testing.T) {
	t.Helper()
	empty := filepath.Join(t.TempDir(), "gitconfig")
	os.WriteFile(empty, nil, 0o644)
	t.Setenv("GIT_CONFIG_GLOBAL", empty)
	t.Setenv("GIT_CONFIG_NOSYSTEM", "1")
}

// A folder with no repository: add a remote that's a new folder on this host,
// commit as a name and email given in the commit box, and push there.
func TestAddRemoteAndPushPlainGit(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("paths")
	}
	quietGit(t)
	ghBin, glabBin = "/nonexistent/gh", "/nonexistent/glab"
	t.Cleanup(func() { ghBin, glabBin = "gh", "glab" })
	dir := t.TempDir()
	root, shared := filepath.Join(dir, "project"), filepath.Join(dir, "shared", "app.git")
	os.MkdirAll(root, 0o755)
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a\n"), 0o644)
	s := &Server{root: root}

	for _, bad := range []string{"", "not a url", "-o evil", "app.git"} {
		if _, err := s.whole().gitAddRemote(nil, []byte(`{"url":"`+bad+`"}`)); err == nil {
			t.Fatalf("%q accepted", bad)
		}
	}
	st := call(t, s.whole().gitAddRemote, map[string]any{"url": shared, "create": true, "branch": "trunk"})
	if st["forge"] != "other" || st["remote"] != shared || st["repo"] != true {
		t.Fatalf("after adding: %v", st)
	}
	if _, err := os.Stat(filepath.Join(shared, "HEAD")); err != nil {
		t.Fatal("no bare repository made")
	}
	if _, err := s.whole().gitAddRemote(nil, []byte(`{"url":"`+shared+`"}`)); err == nil {
		t.Fatal("a second remote was added")
	}
	if got := call(t, s.whole().gitStatus, nil); got["identity"] != false || got["remote"] != true {
		t.Fatalf("status: %v", got)
	}
	// nobody to commit as: asked for
	if _, err := s.whole().gitCommitChanges(nil, []byte(`{"message":"first","paths":["a.txt"]}`)); err == nil || !strings.Contains(err.Error(), "name and email") {
		t.Fatalf("committed with no identity: %v", err)
	}
	if _, err := s.whole().gitCommitChanges(nil, []byte(`{"message":"first","paths":["a.txt"],"name":"Ann","email":"nope"}`)); err == nil {
		t.Fatal("took an email with no @")
	}
	got := call(t, s.whole().gitCommitChanges, map[string]any{"message": "first", "paths": []string{"a.txt"}, "push": true, "name": "Ann", "email": "ann@example.com"})
	if got["pushed"] != "origin/trunk" {
		t.Fatalf("push: %v", got)
	}
	out, _ := exec.Command("git", "-C", shared, "log", "-1", "--format=%an <%ae> %s", "trunk").Output()
	if strings.TrimSpace(string(out)) != "Ann <ann@example.com> first" {
		t.Fatalf("shared repository has %q", out)
	}
}

// GitLab, with a stand-in glab: who's signed in, Publish (the "project" is a
// bare repository on disk), and the remote then reads as GitLab.
func TestPublishToGitLab(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("shell script")
	}
	quietGit(t)
	dir := t.TempDir()
	root, made := filepath.Join(dir, "project"), filepath.Join(dir, "made.git")
	fake := filepath.Join(dir, "glab")
	os.WriteFile(fake, []byte(`#!/bin/sh
case "$*" in
  "api user --hostname gitlab.example.org") echo '{"id":7,"username":"ann","name":"Ann"}' ;;
  "api projects --hostname gitlab.example.org -X POST -f name=app -f path=app -f visibility=private")
    git init --quiet --bare "`+made+`" && echo '{"http_url_to_repo":"`+made+`","web_url":"https://gitlab.example.org/ann/app"}' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
`), 0o755)
	ghBin, glabBin = "/nonexistent/gh", fake
	t.Cleanup(func() { ghBin, glabBin = "gh", "glab" })
	t.Setenv("GITLAB_HOST", "https://gitlab.example.org")
	os.MkdirAll(root, 0o755)
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a\n"), 0o644)
	s := &Server{root: root}

	st := call(t, s.whole().gitGitHub, nil)
	glab := st["glab"].(map[string]any)
	if st["gitlabHost"] != "gitlab.example.org" || glab["loggedIn"] != true || glab["user"] != "ann" || !strings.Contains(glab["loginCmd"].(string), "--setup-git-credential-helper") {
		t.Fatalf("before: %v", st)
	}
	st = call(t, s.whole().gitPublish, map[string]any{"name": "app", "private": true, "forge": "gitlab"})
	if st["remote"] != made || st["hasCommits"] != true {
		t.Fatalf("after: %v", st)
	}
	// a remote on disk has no host: as plain git, but pushed and committed as the GitLab account
	out, _ := exec.Command("git", "-C", made, "log", "-1", "--format=%an <%ae>", "main").Output()
	if strings.TrimSpace(string(out)) != "Ann <7-ann@users.noreply.gitlab.example.org>" {
		t.Fatalf("project has %q", out)
	}
	// and a GitLab address reads as GitLab, with its page
	exec.Command("git", "-C", root, "remote", "set-url", "origin", "git@gitlab.example.org:ann/app.git").Run()
	st = call(t, s.whole().gitGitHub, nil)
	if st["forge"] != "gitlab" || st["slug"] != "ann/app" || st["url"] != "https://gitlab.example.org/ann/app" {
		t.Fatalf("gitlab remote: %v", st)
	}
}

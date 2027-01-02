package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// sites is a folder of sites, opened as the project.
type sites struct {
	t    *testing.T
	s    *Server
	root string
}

func newSites(t *testing.T) *sites {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	// nothing above the test's folder counts, and this computer's own git settings don't
	t.Setenv("GIT_CEILING_DIRECTORIES", filepath.Dir(root))
	t.Setenv("GIT_CONFIG_GLOBAL", os.DevNull)
	s := &Server{root: root, handlers: map[string]handler{}}
	registerGit(s)
	registerGitHub(s)
	return &sites{t, s, root}
}

func (k *sites) write(path, text string) {
	k.t.Helper()
	abs := filepath.Join(k.root, path)
	if err := os.MkdirAll(filepath.Dir(abs), 0o755); err != nil {
		k.t.Fatal(err)
	}
	if err := os.WriteFile(abs, []byte(text), 0o644); err != nil {
		k.t.Fatal(err)
	}
}

func (k *sites) git(dir string, args ...string) string {
	k.t.Helper()
	out, err := gitIn(filepath.Join(k.root, dir), args...)
	if err != nil {
		k.t.Fatalf("git %v in %q: %v", args, dir, err)
	}
	return strings.TrimSpace(string(out))
}

// repo makes a repository with a page in it, committed.
func (k *sites) repo(dir string) {
	k.t.Helper()
	k.write(filepath.Join(dir, "index.html"), dir+" one\n")
	k.git(dir, "init", "-q", "-b", "main")
	k.git(dir, "config", "user.name", "Ann")
	k.git(dir, "config", "user.email", "ann@example.com")
	k.git(dir, "add", "-A")
	k.git(dir, "commit", "-qm", "first of "+dir)
}

// ask calls a handler as the window does.
func (k *sites) ask(method string, params any) (map[string]any, error) {
	k.t.Helper()
	raw, _ := json.Marshal(params)
	v, err := k.s.handlers[method](nil, raw)
	if err != nil {
		return nil, err
	}
	b, _ := json.Marshal(v)
	var m map[string]any
	json.Unmarshal(b, &m)
	return m, nil
}

func (k *sites) must(method string, params any) map[string]any {
	k.t.Helper()
	m, err := k.ask(method, params)
	if err != nil {
		k.t.Fatalf("%s %v: %v", method, params, err)
	}
	return m
}

func (k *sites) looksAgain() { k.s.repos.until = time.Time{} }

// The folder of sites isn't a repository, one site in it is: git's part is about that one,
// with paths that open from the folder.
func TestRepoBelowTheOpenFolder(t *testing.T) {
	k := newSites(t)
	k.write("other/index.html", "no git here\n")
	if st := k.must("git.status", nil); st["repo"] != false || st["at"] != "" || st["problem"] != nil {
		t.Fatalf("no repository anywhere: %v", st)
	}
	k.repo("shop")
	k.looksAgain()
	k.write("shop/index.html", "shop two\n")
	k.write("shop/css/new.css", "a{}\n")
	st := k.must("git.status", nil)
	if st["repo"] != true || st["at"] != "shop" || st["branch"] != "main" {
		t.Fatalf("the site's repository: %v", st)
	}
	if got := fmt.Sprint(st["changes"]); got != "[map[path:shop/index.html status:M] map[path:shop/css/new.css status:?]]" {
		t.Fatalf("changes: %s", got)
	}
	if o := k.must("git.original", map[string]any{"path": "shop/index.html"}); o["content"] != "shop one\n" {
		t.Fatalf("HEAD's version: %v", o)
	}
	log := k.must("git.log", map[string]any{"repo": "shop"})
	if n := len(log["commits"].([]any)); n != 1 {
		t.Fatalf("%d commits", n)
	}
	at := k.must("git.fileAt", map[string]any{"repo": "shop", "rev": log["head"], "path": "index.html"})
	if at["content"] != "shop one\n" {
		t.Fatalf("a file at a commit: %v", at)
	}
	// its changes are committed there, and undone there
	k.must("git.commitChanges", map[string]any{"repo": "shop", "message": "css", "paths": []string{"shop/css/new.css"}})
	if got := k.git("shop", "show", "--name-only", "--format=%s", "HEAD"); got != "css\n\ncss/new.css" {
		t.Fatalf("committed %q", got)
	}
	if _, err := k.ask("git.revert", map[string]any{"path": "shop/index.html"}); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(filepath.Join(k.root, "shop/index.html")); string(b) != "shop one\n" {
		t.Fatalf("after the revert: %q", b)
	}
	// a file deleted along with its folder still has its old version
	os.RemoveAll(filepath.Join(k.root, "shop/css"))
	if o := k.must("git.original", map[string]any{"path": "shop/css/new.css"}); o["content"] != "a{}\n" {
		t.Fatalf("of a folder that's gone: %v", o)
	}
	if _, err := k.ask("git.revert", map[string]any{"path": "shop/css/new.css"}); err != nil {
		t.Fatal(err)
	}
	// Inspect says what its repository knows
	if g := k.s.gitInfoFor("shop/index.html", false); g == nil || g.Subject != "first of shop" || !g.Tracked {
		t.Fatalf("inspect: %+v", g)
	}
	if g := k.s.gitInfoFor("other/index.html", false); g != nil {
		t.Fatalf("inspect outside any repository: %+v", g)
	}
	if _, err := os.Stat(filepath.Join(k.root, ".git")); err == nil {
		t.Fatal("the folder of sites was made a repository")
	}
}

// With several, the window starts with the one worked in last and can name any other.
func TestSeveralReposBelow(t *testing.T) {
	k := newSites(t)
	for _, dir := range []string{"blog", "shop", "clients/ann/site"} {
		k.repo(dir)
	}
	k.repo("shop/node_modules/lib") // a tool's, not yours
	k.repo("a/b/c/deep")            // too far down
	old := time.Now().Add(-time.Hour)
	for _, dir := range []string{"blog", "clients/ann/site"} {
		os.Chtimes(filepath.Join(k.root, dir, ".git/logs/HEAD"), old, old)
	}
	if os.Symlink(filepath.Join(k.root, "blog"), filepath.Join(k.root, "link")) != nil {
		t.Log("no links here")
	}
	st := k.must("git.status", nil)
	if fmt.Sprint(st["repos"]) != "[blog shop clients/ann/site]" || st["at"] != "shop" {
		t.Fatalf("found %v, started with %v", st["repos"], st["at"])
	}
	k.write("blog/index.html", "blog two\n")
	if st := k.must("git.status", map[string]any{"repo": "blog"}); st["at"] != "blog" || len(st["changes"].([]any)) != 1 {
		t.Fatalf("the one asked for: %v", st)
	}
	// never a commit in one of a file in another
	if _, err := k.ask("git.commitChanges", map[string]any{"repo": "shop", "message": "x", "paths": []string{"blog/index.html"}}); err == nil || !strings.Contains(err.Error(), "isn't in the repository shop") {
		t.Fatalf("a file of another repository: %v", err)
	}
	if _, err := k.ask("git.log", map[string]any{"repo": "../elsewhere"}); err == nil {
		t.Fatal("a folder outside the project")
	}
	// the one shown is deleted: what's left is shown, but nothing is done to it unasked
	os.RemoveAll(filepath.Join(k.root, "blog"))
	k.looksAgain()
	if st := k.must("git.status", map[string]any{"repo": "blog"}); st["at"] != "shop" {
		t.Fatalf("after it was deleted: %v", st["at"])
	}
	if _, err := k.ask("git.push", map[string]any{"repo": "blog"}); err != errRepoGone {
		t.Fatalf("pushing one that's gone: %v", err)
	}
}

// A project that's a repository itself works as it always did, and lists the ones in it too.
func TestRepoItselfComesFirst(t *testing.T) {
	k := newSites(t)
	k.repo("vendor/lib")
	k.git("", "init", "-q", "-b", "trunk")
	k.write("a.txt", "a\n")
	st := k.must("git.status", nil)
	if st["at"] != "" || st["branch"] == "main" || fmt.Sprint(st["repos"]) != "[ vendor/lib]" {
		t.Fatalf("at %q, repos %v", st["at"], st["repos"])
	}
	if !slices.ContainsFunc(st["changes"].([]any), func(c any) bool { return c.(map[string]any)["path"] == "a.txt" }) {
		t.Fatalf("changes: %v", st["changes"])
	}
}

// A repository git won't read isn't passed off as none at all: the window says why.
func TestRepoGitWontRead(t *testing.T) {
	k := newSites(t)
	k.repo("shop")
	t.Setenv("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1") // git's own way to test this
	if exec.Command("git", "-C", filepath.Join(k.root, "shop"), "rev-parse").Run() == nil {
		t.Skip("this git doesn't check who owns a repository")
	}
	st := k.must("git.status", nil)
	why, _ := st["problem"].(string)
	if st["repo"] != false || st["at"] != "shop" || !strings.Contains(why, "dubious ownership") || !strings.Contains(why, "safe.directory") {
		t.Fatalf("another login's repository: %v", st)
	}
	if _, err := k.ask("git.github", map[string]any{"repo": "shop"}); err == nil {
		t.Fatal("offers to publish a repository it can't read")
	}
}

// Looking at the changes leaves the index alone, which takes its lock to write: a commit
// made meanwhile, by an agent say, would fail on it.
func TestLookingTakesNoLock(t *testing.T) {
	k := newSites(t)
	k.repo("shop")
	index := filepath.Join(k.root, "shop/.git/index")
	before, err := os.ReadFile(index)
	if err != nil {
		t.Fatal(err)
	}
	later := time.Now().Add(time.Minute) // the same page with another date: git would note that
	os.Chtimes(filepath.Join(k.root, "shop/index.html"), later, later)
	if st := k.must("git.status", nil); len(st["changes"].([]any)) != 0 {
		t.Fatalf("changes: %v", st["changes"])
	}
	if after, _ := os.ReadFile(index); string(after) != string(before) {
		t.Fatal("git.status wrote to the index")
	}
}

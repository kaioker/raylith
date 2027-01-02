package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
)

// Which repository git's part of the window is about. The folder you opened may be one,
// or be part of one, or hold some: a folder of sites, each with its own. Everything
// about a whole repository (its changes, commits, remote) is a method of repo; what's
// about one file asks git beside that file, so it's right whichever repository is shown.

const (
	repoDepth   = 3                // how many folders down a repository is looked for
	maxRepos    = 50               // how many are listed
	maxRepoDirs = 4000             // how many folders are read, looking
	maxRepoTime = 2 * time.Second  // and for how long: a slow disk shouldn't hold up the window
	repoListAge = 10 * time.Second // a list this old is made again, or older if it took long
)

// repo is the project's git as one repository sees it. Its root hides the server's, so
// what's run for it runs there. Paths from the window start at the project all the same.
type repo struct {
	*Server
	root string
	dir  string // root, from the project's folder; "" is the project's folder itself
}

var errRepoGone = errors.New("that repository isn't there any more")

// whole is the folder that was opened, be it a repository or not.
func (s *Server) whole() *repo {
	return &repo{Server: s, root: s.root}
}

// inRepo is a handler about the repository the window names with `repo` ("" is the
// project's folder), or the one to start with when it names none.
func (s *Server) inRepo(h func(*repo, *Conn, json.RawMessage) (any, error)) handler {
	return func(c *Conn, raw json.RawMessage) (any, error) {
		p, err := decode[struct{ Repo *string }](raw)
		if err != nil {
			return nil, err
		}
		if p.Repo == nil {
			return h(s.firstRepo(), c, raw)
		}
		g, err := s.repoAt(*p.Repo)
		if err != nil {
			return nil, err
		}
		return h(g, c, raw)
	}
}

// repoAt is the repository in a folder of the project.
func (s *Server) repoAt(dir string) (*repo, error) {
	root, err := s.resolve(dir)
	if err != nil {
		return nil, err
	}
	if st, err := os.Stat(root); err != nil || !st.IsDir() {
		return nil, errRepoGone
	}
	return &repo{Server: s, root: root, dir: s.wirePath(root)}, nil
}

// firstRepo is what the window starts with: the project's folder if it's in a repository,
// else the one below it that was worked in last. With none, the folder: it can be made one.
func (s *Server) firstRepo() *repo {
	whole := s.whole()
	if in, err := whole.inside(); in || err != nil {
		return whole
	}
	var last *repo
	var at time.Time
	for _, dir := range s.nestedRepos() {
		g, err := s.repoAt(dir)
		if err != nil {
			continue // gone since the list was made
		}
		if t := g.lastUsed(); last == nil || t.After(at) {
			last, at = g, t
		}
	}
	if last == nil {
		return whole
	}
	return last
}

// lastUsed is when something was last committed or checked out here, as far as git noted it.
func (g *repo) lastUsed() time.Time {
	for _, name := range []string{".git/logs/HEAD", ".git/HEAD", ".git"} {
		if st, err := os.Stat(filepath.Join(g.root, filepath.FromSlash(name))); err == nil {
			return st.ModTime()
		}
	}
	return time.Time{}
}

// inside reports whether the folder is in a repository. The error is for one that's there
// but that git won't read, and says why: another login's, mostly.
func (g *repo) inside() (bool, error) {
	_, err := g.git("rev-parse", "--show-prefix")
	if err == nil {
		return true, nil
	}
	if !hasRepo(g.root) || strings.Contains(err.Error(), "not a git repository") {
		return false, nil
	}
	if errors.Is(err, exec.ErrNotFound) {
		return false, errors.New("there's a repository here, but git isn't installed on this host")
	}
	return false, fmt.Errorf("git won't read the repository here: %w", err)
}

// hasRepo reports whether dir or a folder above it has a .git.
func hasRepo(dir string) bool {
	for {
		if _, err := os.Lstat(filepath.Join(dir, ".git")); err == nil {
			return true
		}
		up := filepath.Dir(dir)
		if up == dir {
			return false
		}
		dir = up
	}
}

// repoDirs lists the repositories the window can show, the project's folder first if
// it's in one.
func (s *Server) repoDirs() []string {
	dirs := s.nestedRepos()
	if in, err := s.whole().inside(); in || err != nil {
		return append([]string{""}, dirs...)
	}
	return dirs
}

type repoList struct {
	mu    sync.Mutex
	until time.Time // when it's made again
	dirs  []string
}

// nestedRepos finds the repositories in folders of the project, nearest first. It looks
// neither behind links nor inside the ones it finds.
func (s *Server) nestedRepos() []string {
	s.repos.mu.Lock()
	defer s.repos.mu.Unlock()
	if s.repos.dirs != nil && time.Now().Before(s.repos.until) {
		return slices.Clone(s.repos.dirs)
	}
	found := []string{}
	start := time.Now()
	level, read := []string{s.root}, 0
	for depth := 1; depth <= repoDepth && len(level) > 0; depth++ {
		var next []string
		for _, dir := range level {
			if read++; read > maxRepoDirs || len(found) >= maxRepos || time.Since(start) > maxRepoTime {
				break
			}
			for _, sub := range foldersIn(dir) {
				if _, err := os.Lstat(filepath.Join(sub, ".git")); err != nil {
					next = append(next, sub)
				} else if len(found) < maxRepos {
					found = append(found, s.wirePath(sub))
				}
			}
		}
		level = next
	}
	s.repos.dirs, s.repos.until = found, time.Now().Add(max(repoListAge, 30*time.Since(start)))
	return slices.Clone(found)
}

// foldersIn lists dir's folders that may hold work of yours: not hidden ones, nor what
// tools install and build.
func foldersIn(dir string) []string {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil // not this login's to read
	}
	var dirs []string
	for _, e := range entries {
		name := e.Name()
		if e.IsDir() && !strings.HasPrefix(name, ".") && !ignoredNames[name] && !unwatchedNames[name] {
			dirs = append(dirs, filepath.Join(dir, name))
		}
	}
	return dirs
}

// ---- paths -----------------------------------------------------------------

// wire is a path of the repository as the window knows it: from the project's folder.
func (g *repo) wire(path string) string {
	if g.dir == "" {
		return path
	}
	return g.dir + "/" + path
}

// own is the opposite: a path from the window, from the repository's folder.
func (g *repo) own(path string) (string, error) {
	if g.dir == "" {
		return path, nil
	}
	rest, ok := strings.CutPrefix(filepath.ToSlash(path), g.dir+"/")
	if !ok || rest == "" {
		return "", fmt.Errorf("%s isn't in the repository %s", path, g.dir)
	}
	return rest, nil
}

// resolve is a path of the repository on disk.
func (g *repo) resolve(path string) (string, error) {
	return g.Server.resolve(g.wire(path))
}

// beside is where to ask git about a file, and the file's path from there: its own folder,
// so the answer is its own repository's. A folder that's gone with it leaves the nearest
// one above.
func (s *Server) beside(path string) (dir, name string, err error) {
	abs, err := s.resolve(path)
	if err != nil {
		return "", "", err
	}
	dir, name = filepath.Dir(abs), filepath.Base(abs)
	for within(s.root, dir) && dir != s.root {
		if st, err := os.Stat(dir); err == nil && st.IsDir() {
			break
		}
		dir, name = filepath.Dir(dir), filepath.Base(dir)+"/"+name
	}
	return dir, name, nil
}

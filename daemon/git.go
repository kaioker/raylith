package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"regexp"
	"strconv"
	"strings"
	"unicode/utf8"
)

// Git gives the "what did the agent change?" review view: status lists the
// changed files, original returns the HEAD version for Monaco's diff editor.

func registerGit(s *Server) {
	s.handlers["git.status"] = s.gitStatus
	s.handlers["git.original"] = s.gitOriginal
	s.handlers["git.originalBytes"] = s.gitOriginalBytes
	s.handlers["git.revert"] = s.gitRevert
	s.handlers["git.log"] = s.gitLog
	s.handlers["git.commit"] = s.gitCommit
	s.handlers["git.fileAt"] = s.gitFileAt
	registerCommit(s)
}

func (s *Server) git(args ...string) ([]byte, error) {
	cmd := exec.Command("git", args...)
	cmd.Dir = s.root
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		msg := strings.TrimSpace(stderr.String())
		if msg == "" {
			msg = err.Error()
		}
		return out, errors.New(msg)
	}
	return out, nil
}

type change struct {
	Path   string `json:"path"`
	Status string `json:"status"`        // M, A, D, R, ?
	Old    string `json:"old,omitempty"` // R: where it was (committing takes both)
}

func (s *Server) gitStatus(c *Conn, _ json.RawMessage) (any, error) {
	prefixOut, err := s.git("rev-parse", "--show-prefix")
	if err != nil {
		return map[string]any{"repo": false, "changes": []change{}}, nil
	}
	prefix := strings.TrimSpace(string(prefixOut))

	out, err := s.git("status", "--porcelain=v1", "-z", "--untracked-files=all")
	if err != nil {
		return nil, err
	}
	changes := []change{}
	fields := strings.Split(string(out), "\x00")
	for i := 0; i < len(fields); i++ {
		f := fields[i]
		if len(f) < 4 {
			continue
		}
		xy, path := f[:2], f[3:]
		old := ""
		if xy[0] == 'R' || xy[0] == 'C' {
			i++ // rename: the next field is the old path
			if i < len(fields) && xy[0] == 'R' && strings.HasPrefix(fields[i], prefix) {
				old = strings.TrimPrefix(fields[i], prefix)
			}
		}
		// porcelain paths are relative to the repo top; keep only ours
		if !strings.HasPrefix(path, prefix) {
			continue
		}
		path = strings.TrimPrefix(path, prefix)
		st := strings.TrimSpace(xy)
		switch {
		case xy == "??":
			st = "?"
		case strings.Contains(xy, "D"):
			st = "D"
		case strings.Contains(xy, "A"):
			st = "A"
		case strings.Contains(xy, "R"):
			st = "R"
		default:
			st = "M"
		}
		changes = append(changes, change{Path: path, Status: st, Old: old})
	}
	branch := ""
	if b, err := s.git("rev-parse", "--abbrev-ref", "HEAD"); err == nil {
		branch = strings.TrimSpace(string(b)) // "HEAD" when detached
	}
	// commits not pushed yet: -1 with no upstream to count from
	ahead := -1
	if out, err := s.git("rev-list", "--count", "@{upstream}..HEAD"); err == nil {
		ahead, _ = strconv.Atoi(strings.TrimSpace(string(out)))
	}
	remotes, _ := s.git("remote")
	remote := strings.TrimSpace(string(remotes)) != ""
	return map[string]any{"repo": true, "changes": changes, "branch": branch, "ahead": ahead, "remote": remote, "identity": s.hasIdentity()}, nil
}

func (s *Server) gitOriginal(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	if _, err := s.resolve(p.Path); err != nil {
		return nil, err
	}
	out, err := s.git("show", "HEAD:./"+p.Path)
	if err != nil {
		return map[string]any{"exists": false, "content": ""}, nil
	}
	return textOrBinary(out), nil
}

// maxOriginalBytes is the most git.originalBytes sends: a picture to compare,
// not a disk image.
const maxOriginalBytes = 64 << 20

// gitOriginalBytes is git.original for files that aren't text: the HEAD
// version base64'd, or only its size when it's over maxOriginalBytes.
func (s *Server) gitOriginalBytes(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	if _, err := s.resolve(p.Path); err != nil {
		return nil, err
	}
	sizeOut, err := s.git("cat-file", "-s", "HEAD:./"+p.Path)
	if err != nil {
		return map[string]any{"exists": false}, nil
	}
	size, _ := strconv.ParseInt(strings.TrimSpace(string(sizeOut)), 10, 64)
	if size > maxOriginalBytes {
		return map[string]any{"exists": true, "size": size, "tooLarge": true}, nil
	}
	out, err := s.git("show", "HEAD:./"+p.Path)
	if err != nil {
		return nil, err
	}
	return map[string]any{"exists": true, "size": len(out), "data": base64.StdEncoding.EncodeToString(out)}, nil
}

// gitRevert puts a file back to HEAD, or deletes it if HEAD never had it.
// The UI confirms before calling this.
func (s *Server) gitRevert(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	if _, err := s.git("cat-file", "-e", "HEAD:./"+p.Path); err == nil {
		_, err := s.git("checkout", "HEAD", "--", p.Path)
		return nil, err
	}
	s.git("rm", "--cached", "--quiet", "--", p.Path) // in case it was staged
	return nil, os.Remove(abs)
}

// ---- history (the History view's graph) ------------------------------------

type commit struct {
	Hash    string   `json:"hash"`
	Parents []string `json:"parents"`
	Author  string   `json:"author"`
	Time    int64    `json:"time"`
	Refs    []string `json:"refs"`
	Subject string   `json:"subject"`
}

// gitLog lists recent commits on every branch, tag and remote, newest first in
// topological order (a commit before its parents), for drawing the graph.
func (s *Server) gitLog(c *Conn, raw json.RawMessage) (any, error) {
	p, _ := decode[struct{ Limit int }](raw)
	if p.Limit <= 0 || p.Limit > 2000 {
		p.Limit = 300
	}
	if _, err := s.git("rev-parse", "--verify", "--quiet", "HEAD"); err != nil {
		return map[string]any{"commits": []commit{}, "head": ""}, nil
	}
	out, err := s.git("log", "--branches", "--tags", "--remotes", "HEAD", "--topo-order",
		"-n", strconv.Itoa(p.Limit), "--format=%H%x1f%P%x1f%an%x1f%at%x1f%D%x1f%s%x1e")
	if err != nil {
		return nil, err
	}
	commits := []commit{}
	for _, rec := range strings.Split(string(out), "\x1e") {
		f := strings.Split(strings.TrimLeft(rec, "\n"), "\x1f")
		if len(f) < 6 {
			continue
		}
		t, _ := strconv.ParseInt(f[3], 10, 64)
		refs := []string{}
		for _, r := range strings.Split(f[4], ", ") {
			if r = strings.TrimSpace(r); r != "" && r != "origin/HEAD" && !strings.HasSuffix(r, "/HEAD") {
				refs = append(refs, r)
			}
		}
		parents := strings.Fields(f[1])
		if parents == nil {
			parents = []string{}
		}
		commits = append(commits, commit{Hash: f[0], Parents: parents, Author: f[2], Time: t, Refs: refs, Subject: f[5]})
	}
	head, _ := s.git("rev-parse", "HEAD")
	return map[string]any{"commits": commits, "head": strings.TrimSpace(string(head))}, nil
}

var hashRe = regexp.MustCompile(`^[0-9a-f]{7,64}$`)

// gitCommit gives one commit's message and the files it changed (against its
// first parent). Paths are relative to the repository's top.
func (s *Server) gitCommit(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Hash string }](raw)
	if err != nil {
		return nil, err
	}
	if !hashRe.MatchString(p.Hash) {
		return nil, errors.New("bad commit id")
	}
	body, err := s.git("log", "-1", "--format=%an <%ae>%x1f%at%x1f%B", p.Hash)
	if err != nil {
		return nil, err
	}
	f := strings.SplitN(string(body), "\x1f", 3)
	if len(f) < 3 {
		return nil, errors.New("unexpected git output")
	}
	t, _ := strconv.ParseInt(f[1], 10, 64)
	parents, _ := s.git("log", "-1", "--format=%P", p.Hash)
	args := []string{"diff-tree", "-r", "-M", "--name-status", "-z", "--root", p.Hash}
	parent := ""
	if ps := strings.Fields(string(parents)); len(ps) > 0 {
		parent = ps[0]
		args = []string{"diff-tree", "-r", "-M", "--name-status", "-z", parent, p.Hash}
	}
	out, err := s.git(args...)
	if err != nil {
		return nil, err
	}
	files := []map[string]string{}
	parts := strings.Split(string(out), "\x00")
	for i := 0; i+1 < len(parts); i++ {
		st := parts[i]
		if st == "" {
			continue
		}
		path, old := parts[i+1], ""
		i++
		if (st[0] == 'R' || st[0] == 'C') && i+1 < len(parts) {
			old, path = path, parts[i+1]
			i++
		}
		files = append(files, map[string]string{"status": st[:1], "path": path, "old": old})
	}
	return map[string]any{"author": f[0], "time": t, "message": strings.TrimSpace(f[2]), "parent": parent, "files": files}, nil
}

// gitFileAt is a file's content at a commit ("" with exists=false if it had none).
func (s *Server) gitFileAt(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Rev, Path string }](raw)
	if err != nil {
		return nil, err
	}
	if !hashRe.MatchString(p.Rev) || strings.HasPrefix(p.Path, "-") || strings.Contains(p.Path, "..") {
		return nil, errors.New("bad revision or path")
	}
	out, err := s.git("show", p.Rev+":"+p.Path)
	if err != nil {
		return map[string]any{"exists": false, "content": ""}, nil
	}
	return textOrBinary(out), nil
}

// textOrBinary is a file's content for a text diff, or word that it has none:
// what isn't text would arrive mangled.
func textOrBinary(out []byte) map[string]any {
	head := out[:min(len(out), 8000)]
	if bytes.IndexByte(head, 0) >= 0 || !utf8.Valid(out) {
		return map[string]any{"exists": true, "content": "", "binary": true}
	}
	return map[string]any{"exists": true, "content": string(out)}
}

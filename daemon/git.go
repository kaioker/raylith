package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"strings"
)

// Git gives the "what did the agent change?" review view: status lists the
// changed files, original returns the HEAD version for Monaco's diff editor.

func registerGit(s *Server) {
	s.handlers["git.status"] = s.gitStatus
	s.handlers["git.original"] = s.gitOriginal
	s.handlers["git.revert"] = s.gitRevert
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
	Status string `json:"status"` // M, A, D, R, ?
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
		if xy[0] == 'R' || xy[0] == 'C' {
			i++ // rename: the next field is the old path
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
		changes = append(changes, change{Path: path, Status: st})
	}
	branch := ""
	if b, err := s.git("rev-parse", "--abbrev-ref", "HEAD"); err == nil {
		branch = strings.TrimSpace(string(b)) // "HEAD" when detached
	}
	return map[string]any{"repo": true, "changes": changes, "branch": branch}, nil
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
	return map[string]any{"exists": true, "content": string(out)}, nil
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

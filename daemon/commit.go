package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
)

// Committing from Changes: the files you tick, with your message, and pushing
// them if you like. Git hooks run as they would in a terminal.

func registerCommit(s *Server) {
	s.handlers["git.commitChanges"] = s.gitCommitChanges
	s.handlers["git.push"] = s.gitPush
}

// gitCommitChanges commits `paths` (relative to the project, as git.status
// gives them) and nothing else, even what was staged before; with push, pushes too.
// A failed push leaves the commit made: the answer says why it didn't go.
func (s *Server) gitCommitChanges(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Message string   `json:"message"`
		Paths   []string `json:"paths"`
		Push    bool     `json:"push"`
	}](raw)
	if err != nil {
		return nil, err
	}
	msg := strings.TrimSpace(p.Message)
	if msg == "" {
		return nil, errors.New("write a message first: what changed, and why")
	}
	if len(p.Paths) == 0 {
		return nil, errors.New("tick at least one file to commit")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	if err := s.ensureIdentity(ctx); err != nil {
		return nil, err
	}
	// new files have to be known to git before a commit can take only them; gone
	// ones (deleted, or a rename's old name) are staged as gone
	var here, gone []string
	for _, path := range p.Paths {
		if _, err := os.Lstat(filepath.Join(s.root, path)); err == nil {
			here = append(here, path)
		} else {
			gone = append(gone, path)
		}
	}
	if len(here) > 0 {
		if _, err := s.git(append([]string{"add", "-A", "--"}, here...)...); err != nil {
			return nil, err
		}
	}
	if len(gone) > 0 {
		if _, err := s.git(append([]string{"rm", "--cached", "--quiet", "--ignore-unmatch", "-r", "--"}, gone...)...); err != nil {
			return nil, err
		}
	}
	if _, err := s.git(append([]string{"commit", "--quiet", "-m", msg, "--"}, p.Paths...)...); err != nil {
		return nil, err
	}
	hash, _ := s.git("rev-parse", "--short", "HEAD")
	res := map[string]any{"hash": strings.TrimSpace(string(hash))}
	if p.Push {
		if to, err := s.push(ctx); err != nil {
			res["pushError"] = err.Error()
		} else {
			res["pushed"] = to
		}
	}
	return res, nil
}

// gitPush pushes the commits not on the remote yet.
func (s *Server) gitPush(c *Conn, _ json.RawMessage) (any, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	to, err := s.push(ctx)
	if err != nil {
		return nil, err
	}
	return map[string]any{"pushed": to}, nil
}

// push pushes the branch to its upstream; a branch without one goes to origin
// (or the only remote) under its own name, which becomes its upstream. Says where.
func (s *Server) push(ctx context.Context) (string, error) {
	args := []string{"push", "--quiet"}
	to := ""
	if out, err := s.git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"); err == nil {
		to = strings.TrimSpace(string(out))
	} else {
		branch, _ := s.git("rev-parse", "--abbrev-ref", "HEAD")
		b := strings.TrimSpace(string(branch))
		if b == "" || b == "HEAD" {
			return "", errors.New("not on a branch, so there's nowhere to push")
		}
		remote, err := s.pushRemote()
		if err != nil {
			return "", err
		}
		args = append(args, "--set-upstream", remote, b)
		to = remote + "/" + b
	}
	cmd := exec.CommandContext(ctx, "git", args...)
	cmd.Dir = s.root
	// never a prompt nobody can answer; gh's own sign-in, where it set git up to use it
	env := append(os.Environ(), "GIT_TERMINAL_PROMPT=0")
	if bin, err := findClaude(ghBin); err == nil {
		env = append(env, "PATH="+filepath.Dir(bin)+string(os.PathListSeparator)+os.Getenv("PATH"))
	}
	cmd.Env = env
	hideWindow(cmd)
	if _, err := runOut(cmd); err != nil {
		return "", fmt.Errorf("push failed: %v", err)
	}
	return to, nil
}

// pushRemote is origin, or the only remote there is.
func (s *Server) pushRemote() (string, error) {
	out, _ := s.git("remote")
	remotes := strings.Fields(string(out))
	switch {
	case len(remotes) == 0:
		return "", errors.New("this repository has no remote to push to: publish it to GitHub first")
	case len(remotes) == 1:
		return remotes[0], nil
	}
	for _, r := range remotes {
		if r == "origin" {
			return r, nil
		}
	}
	return "", fmt.Errorf("this branch has no upstream, and there's no origin among %s", strings.Join(remotes, ", "))
}

// ensureIdentity makes sure git knows who's committing: with no name and email
// on the host, the GitHub account's, with its private address.
func (s *Server) ensureIdentity(ctx context.Context) error {
	if email, _ := s.git("config", "user.email"); strings.TrimSpace(string(email)) != "" {
		return nil
	}
	bin, err := findClaude(ghBin)
	if err != nil {
		return errors.New("git has no name and email on this host: set them with git config --global user.name and user.email, or install the GitHub CLI")
	}
	out, err := runOut(s.gh(ctx, bin, "api", "user", "--jq", `.login + " " + (.id|tostring)`))
	f := strings.Fields(string(out))
	if err != nil || len(f) != 2 {
		return fmt.Errorf("git has no name and email on this host, and GitHub didn't say who you are: %v", err)
	}
	s.git("config", "user.name", f[0])
	s.git("config", "user.email", f[1]+"+"+f[0]+"@users.noreply.github.com")
	return nil
}

// runOut runs cmd for its output; an error says what it printed to stderr.
func runOut(cmd *exec.Cmd) ([]byte, error) {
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

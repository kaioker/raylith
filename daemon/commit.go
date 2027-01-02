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
	s.handlers["git.commitChanges"] = s.inRepo((*repo).gitCommitChanges)
	s.handlers["git.push"] = s.inRepo((*repo).gitPush)
}

// gitCommitChanges commits `paths` (relative to the project, as git.status
// gives them) and nothing else, even what was staged before; with push, pushes too.
// A failed push leaves the commit made: the answer says why it didn't go.
func (g *repo) gitCommitChanges(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Message string   `json:"message"`
		Paths   []string `json:"paths"`
		Push    bool     `json:"push"`
		Name    string   `json:"name"`  // who's committing, for a repository that
		Email   string   `json:"email"` // doesn't know yet (kept in its config)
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
	if name, email := strings.TrimSpace(p.Name), strings.TrimSpace(p.Email); name != "" || email != "" {
		if name == "" || !strings.Contains(email, "@") || strings.ContainsAny(name+email, "\n<>") {
			return nil, errors.New("give a name and an email address for your commits")
		}
		g.git("config", "user.name", name)
		g.git("config", "user.email", email)
	}
	if err := g.ensureIdentity(ctx); err != nil {
		return nil, err
	}
	// new files have to be known to git before a commit can take only them; gone
	// ones (deleted, or a rename's old name) are staged as gone
	var here, gone []string
	for i, path := range p.Paths {
		path, err := g.own(path)
		if err != nil {
			return nil, err
		}
		p.Paths[i] = path
		if _, err := os.Lstat(filepath.Join(g.root, path)); err == nil {
			here = append(here, path)
		} else {
			gone = append(gone, path)
		}
	}
	if len(here) > 0 {
		if _, err := g.git(append([]string{"add", "-A", "--"}, here...)...); err != nil {
			return nil, err
		}
	}
	if len(gone) > 0 {
		if _, err := g.git(append([]string{"rm", "--cached", "--quiet", "--ignore-unmatch", "-r", "--"}, gone...)...); err != nil {
			return nil, err
		}
	}
	if _, err := g.git(append([]string{"commit", "--quiet", "-m", msg, "--"}, p.Paths...)...); err != nil {
		return nil, err
	}
	hash, _ := g.git("rev-parse", "--short", "HEAD")
	res := map[string]any{"hash": strings.TrimSpace(string(hash))}
	if p.Push {
		if to, err := g.push(ctx); err != nil {
			res["pushError"] = err.Error()
		} else {
			res["pushed"] = to
		}
	}
	return res, nil
}

// gitPush pushes the commits not on the remote yet.
func (g *repo) gitPush(c *Conn, _ json.RawMessage) (any, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	to, err := g.push(ctx)
	if err != nil {
		return nil, err
	}
	return map[string]any{"pushed": to}, nil
}

// push pushes the branch to its upstream; a branch without one goes to origin
// (or the only remote) under its own name, which becomes its upstream. Says where.
func (g *repo) push(ctx context.Context) (string, error) {
	args := []string{"push", "--quiet"}
	to := ""
	if out, err := g.git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"); err == nil {
		to = strings.TrimSpace(string(out))
	} else {
		branch, _ := g.git("rev-parse", "--abbrev-ref", "HEAD")
		b := strings.TrimSpace(string(branch))
		if b == "" || b == "HEAD" {
			return "", errors.New("not on a branch, so there's nowhere to push")
		}
		remote, err := g.pushRemote()
		if err != nil {
			return "", err
		}
		args = append(args, "--set-upstream", remote, b)
		to = remote + "/" + b
	}
	cmd := exec.CommandContext(ctx, "git", args...)
	cmd.Dir = g.root
	// never a prompt nobody can answer; gh's and glab's own sign-ins, where
	// they set git up to use them
	env := append(os.Environ(), "GIT_TERMINAL_PROMPT=0")
	path := os.Getenv("PATH")
	for _, name := range []string{ghBin, glabBin} {
		if bin, err := findClaude(name); err == nil {
			path = filepath.Dir(bin) + string(os.PathListSeparator) + path
		}
	}
	env = append(env, "PATH="+path)
	cmd.Env = env
	hideWindow(cmd)
	if _, err := runOut(cmd); err != nil {
		return "", fmt.Errorf("push failed: %v", err)
	}
	return to, nil
}

// pushRemote is origin, or the only remote there is.
func (g *repo) pushRemote() (string, error) {
	out, _ := g.git("remote")
	remotes := strings.Fields(string(out))
	switch {
	case len(remotes) == 0:
		return "", errors.New("this repository has no remote to push to: publish it or add a remote first")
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

// hasIdentity says whether git knows who's committing here.
func (g *repo) hasIdentity() bool {
	email, _ := g.git("config", "user.email")
	return strings.TrimSpace(string(email)) != ""
}

// ensureIdentity makes sure git knows who's committing: with no name and email
// on the host, the signed-in GitHub account's (its private address), else the
// GitLab one's (its commit address, or its private one).
func (g *repo) ensureIdentity(ctx context.Context) error {
	if g.hasIdentity() {
		return nil
	}
	if bin, err := findClaude(ghBin); err == nil {
		out, err := runOut(g.gh(ctx, bin, "api", "user", "--jq", `.login + " " + (.id|tostring)`))
		if f := strings.Fields(string(out)); err == nil && len(f) == 2 {
			g.git("config", "user.name", f[0])
			g.git("config", "user.email", f[1]+"+"+f[0]+"@users.noreply.github.com")
			return nil
		}
	}
	if bin, err := findClaude(glabBin); err == nil {
		host := gitlabHost()
		if h, _ := remoteParts(string(must(g.git("remote", "get-url", "origin")))); h != "" && forgeOf(h) == "gitlab" {
			host = h
		}
		if u, err := g.glabWho(ctx, bin, host); err == nil {
			email := u.CommitEmail
			if email == "" {
				email = fmt.Sprintf("%d-%s@users.noreply.%s", u.ID, u.Username, host)
			}
			name := u.Name
			if name == "" {
				name = u.Username
			}
			g.git("config", "user.name", name)
			g.git("config", "user.email", email)
			return nil
		}
	}
	return errors.New("git doesn't know who you are on this host: fill in a name and email for your commits")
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

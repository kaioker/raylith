package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"time"
)

// Where a repository lives: GitHub (github.go), GitLab, or any other git
// server, by origin's address. GitLab goes through its own CLI, glab, signed
// in as you on the host, as GitHub goes through gh: no tokens pass through
// Raylith. Any other remote is plain git: commit and push work as they do in a
// terminal, and a project with none can be given one (git.addRemote).

var glabBin = "glab"

func registerForge(s *Server) {
	s.handlers["git.addRemote"] = s.inRepo((*repo).gitAddRemote)
}

// remoteParts splits a remote address into its host and path: scp-like
// (git@host:group/name.git), ssh:// or https://. A local path has no host.
func remoteParts(remote string) (host, path string) {
	r := strings.TrimSpace(remote)
	if u, err := url.Parse(r); err == nil && u.Scheme != "" && u.Host != "" {
		return strings.ToLower(u.Hostname()), cleanSlug(u.Path)
	}
	// user@host:path, but not C:\path or a URL with no host (file:///…)
	if i := strings.Index(r, ":"); i > 1 && !strings.Contains(r[:i], "/") && !strings.Contains(r, "://") {
		h := r[:i]
		if at := strings.LastIndex(h, "@"); at >= 0 {
			h = h[at+1:]
		}
		return strings.ToLower(h), cleanSlug(r[i+1:])
	}
	return "", ""
}

func cleanSlug(p string) string {
	return strings.TrimSuffix(strings.Trim(p, "/"), ".git")
}

// glabHosts are the GitLab servers glab has been signed in to on this host,
// from its config file; `def` is the one it uses by default.
func glabHosts() (hosts []string, def string) {
	var dirs []string
	if d := os.Getenv("GLAB_CONFIG_DIR"); d != "" {
		dirs = append(dirs, d)
	}
	if d, err := os.UserConfigDir(); err == nil {
		dirs = append(dirs, filepath.Join(d, "glab-cli"))
	}
	if h, err := os.UserHomeDir(); err == nil {
		dirs = append(dirs, filepath.Join(h, ".config", "glab-cli"))
	}
	for _, d := range dirs {
		b, err := os.ReadFile(filepath.Join(d, "config.yml"))
		if err != nil {
			continue
		}
		in := false
		for _, line := range strings.Split(string(b), "\n") {
			t := strings.TrimRight(line, " \r")
			switch {
			case strings.HasPrefix(t, "host:"):
				def = strings.Trim(strings.TrimSpace(strings.TrimPrefix(t, "host:")), `"'`)
			case t == "hosts:":
				in = true
			case in && t != "" && !strings.HasPrefix(t, " ") && !strings.HasPrefix(t, "#"):
				in = false
			case in && strings.HasPrefix(t, "    ") && !strings.HasPrefix(t, "     ") && strings.HasSuffix(t, ":"):
				hosts = append(hosts, strings.ToLower(strings.Trim(strings.TrimSpace(strings.TrimSuffix(t, ":")), `"'`)))
			}
		}
		return hosts, def
	}
	return nil, ""
}

// forgeOf names where a remote host is: "github", "gitlab" or "other".
func forgeOf(host string) string {
	switch {
	case host == "github.com":
		return "github"
	case strings.Contains(host, "gitlab"):
		return "gitlab"
	}
	hosts, _ := glabHosts()
	for _, h := range hosts {
		if h == host {
			return "gitlab"
		}
	}
	return "other"
}

// gitlabHost is the GitLab server a new project goes to: GITLAB_HOST, else
// glab's default, else gitlab.com.
func gitlabHost() string {
	for _, k := range []string{"GITLAB_HOST", "GL_HOST"} {
		if h := strings.TrimSpace(os.Getenv(k)); h != "" {
			if host, _ := remoteParts(h); host != "" {
				return host
			}
			return strings.ToLower(h)
		}
	}
	if _, def := glabHosts(); def != "" {
		if host, _ := remoteParts(def); host != "" {
			return host
		}
		return strings.ToLower(def)
	}
	return "gitlab.com"
}

// glabInstallCmd is a one-line install for this host's package manager, or ""
// (Debian and Ubuntu have no official package: the card links the install page).
func glabInstallCmd() string {
	sudo := "sudo "
	if os.Geteuid() == 0 {
		sudo = ""
	}
	switch {
	case runtime.GOOS == "windows" && which("winget"):
		return "winget install glab.glab"
	case which("brew"):
		return "brew install glab"
	case runtime.GOOS != "linux":
		return ""
	case which("dnf"):
		return sudo + "dnf install -y glab"
	case which("pacman"):
		return sudo + "pacman -S --noconfirm glab"
	case which("apk"):
		return sudo + "apk add glab"
	case which("snap"):
		return sudo + "snap install glab"
	}
	return ""
}

type glabUser struct {
	ID          int64  `json:"id"`
	Username    string `json:"username"`
	Name        string `json:"name"`
	CommitEmail string `json:"commit_email"`
}

// glabWho is who glab is signed in as on `host`.
func (s *Server) glabWho(ctx context.Context, bin, host string) (glabUser, error) {
	var u glabUser
	out, err := runOut(s.gh(ctx, bin, "api", "user", "--hostname", host))
	if err != nil {
		return u, err
	}
	if err := json.Unmarshal(out, &u); err != nil || u.Username == "" {
		return u, fmt.Errorf("glab didn't say who you are on %s", host)
	}
	return u, nil
}

func (s *Server) glabStatus(host string) ghCLI {
	st := ghCLI{InstallCmd: glabInstallCmd()}
	bin, err := findClaude(glabBin)
	if err != nil {
		return st
	}
	st.Installed = true
	// it also sets git up to push over https with the same login
	st.LoginCmd = shellQuote(bin) + " auth login --hostname " + shellQuote(host) + " --setup-git-credential-helper"
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	if u, err := s.glabWho(ctx, bin, host); err == nil {
		st.LoggedIn, st.User = true, u.Username
	}
	return st
}

// publishGitLab makes a project on GitLab for this repository (which has its
// first commit by now), adds it as origin and pushes. The project stays if the
// push fails: the error says so, and Push tries again.
func (g *repo) publishGitLab(ctx context.Context, req publishReq, host string) error {
	bin, err := findClaude(glabBin)
	if err != nil {
		return errors.New("GitLab's CLI (glab) isn't installed on this host")
	}
	vis := "private"
	if !req.Private {
		vis = "public"
	}
	args := []string{"api", "projects", "--hostname", host, "-X", "POST", "-f", "name=" + req.Name, "-f", "path=" + req.Name, "-f", "visibility=" + vis}
	if d := strings.TrimSpace(req.Description); d != "" {
		args = append(args, "-f", "description="+d)
	}
	out, err := runOut(g.gh(ctx, bin, args...))
	if err != nil {
		return fmt.Errorf("GitLab didn't make the project: %v", err)
	}
	var p struct {
		HTTP string `json:"http_url_to_repo"`
		Web  string `json:"web_url"`
	}
	if err := json.Unmarshal(out, &p); err != nil || p.HTTP == "" {
		return fmt.Errorf("GitLab's answer had no address for the new project: %s", strings.TrimSpace(string(out)))
	}
	if _, err := g.git("remote", "add", "origin", p.HTTP); err != nil {
		return err
	}
	if _, err := g.push(ctx); err != nil {
		return fmt.Errorf("made %s, but %v", p.Web, err)
	}
	return nil
}

var scpRemote = regexp.MustCompile(`^[\w.-]+@[\w.-]+:\S+$`)

// gitAddRemote gives the project a remote, origin, making it a repository
// first if it isn't one. With create and a folder on this host for the
// address, an empty repository is made there to push to.
func (g *repo) gitAddRemote(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		URL    string `json:"url"`
		Create bool   `json:"create"`
		Branch string `json:"branch"`
	}](raw)
	if err != nil {
		return nil, err
	}
	u := strings.TrimSpace(p.URL)
	local := filepath.IsAbs(u) || strings.HasPrefix(u, "file://")
	switch {
	case u == "" || strings.ContainsAny(u, " \t\n") || strings.HasPrefix(u, "-"):
		return nil, errors.New("paste the repository's address: https://…, ssh://…, user@host:path, or a folder on this host")
	case !local && !scpRemote.MatchString(u) && !regexp.MustCompile(`^(https?|ssh|git)://`).MatchString(u):
		return nil, fmt.Errorf("%q doesn't look like a repository address", u)
	}
	if r, err := g.git("remote"); err == nil && strings.TrimSpace(string(r)) != "" {
		return nil, errors.New("this repository already has a remote")
	}
	if local && p.Create {
		dir := strings.TrimPrefix(u, "file://")
		if within(g.root, dir) {
			return nil, errors.New("put the shared repository outside the project folder")
		}
		if _, err := os.Stat(dir); err == nil {
			if _, err := exec.Command("git", "-C", dir, "rev-parse", "--is-bare-repository").Output(); err != nil {
				return nil, fmt.Errorf("%s exists and isn't a git repository", dir)
			}
		} else {
			cmd := exec.Command("git", "init", "--quiet", "--bare", dir)
			hideWindow(cmd)
			if _, err := runOut(cmd); err != nil {
				return nil, fmt.Errorf("couldn't make a repository at %s: %v", dir, err)
			}
		}
	}
	if _, err := g.git("rev-parse", "--git-dir"); err != nil {
		if err := g.initRepo(p.Branch); err != nil {
			return nil, err
		}
	}
	if _, err := g.git("remote", "add", "origin", u); err != nil {
		return nil, err
	}
	st, _ := g.gitGitHub(c, nil)
	return st, nil
}

// initRepo makes the project a git repository on `branch` (main if empty).
func (g *repo) initRepo(branch string) error {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		branch = "main"
	}
	if !validBranch.MatchString(branch) || strings.HasPrefix(branch, "-") || strings.Contains(branch, "..") {
		return fmt.Errorf("%q can't be a branch name", branch)
	}
	if _, err := g.git("init", "--quiet", "-b", branch); err != nil {
		// git before 2.28 has no -b
		if _, err := g.git("init", "--quiet"); err != nil {
			return err
		}
		g.git("symbolic-ref", "HEAD", "refs/heads/"+branch)
	}
	return nil
}

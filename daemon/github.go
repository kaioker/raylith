package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"time"
)

// "Make this a GitHub project": the Changes tab's Publish button. It uses the
// GitHub CLI (gh) on the host, logged in as the user, so no tokens pass
// through Raylith. git.github reports where the folder stands, git.preview
// lists what a first commit would upload (with secrets and huge files picked
// out), and git.publish does git init, the first commit and gh repo create.

var ghBin = "gh" // -gh

func registerGitHub(s *Server) {
	s.handlers["git.github"] = s.inRepo((*repo).gitGitHub)
	s.handlers["git.preview"] = s.inRepo((*repo).gitPreview)
	s.handlers["git.publish"] = s.inRepo((*repo).gitPublish)
	registerForge(s)
}

type ghCLI struct {
	Installed  bool   `json:"installed"`
	LoggedIn   bool   `json:"loggedIn"`
	User       string `json:"user,omitempty"`
	InstallCmd string `json:"installCmd,omitempty"` // empty: no one-line install here
	LoginCmd   string `json:"loginCmd,omitempty"`
}

type ghState struct {
	Repo       bool   `json:"repo"`
	Top        string `json:"top,omitempty"` // set when the folder is inside a bigger repository
	HasCommits bool   `json:"hasCommits"`
	Remote     string `json:"remote,omitempty"` // origin's URL
	Forge      string `json:"forge,omitempty"`  // where origin is: github, gitlab or other
	Host       string `json:"host,omitempty"`   // origin's server
	Slug       string `json:"slug,omitempty"`   // owner/name (GitLab: group/…/name) on GitHub or GitLab
	URL        string `json:"url,omitempty"`    // its page there
	Name       string `json:"name"`             // a suggested repository name
	Gh         ghCLI  `json:"gh"`
	GitLabHost string `json:"gitlabHost,omitempty"` // where a GitLab project goes, or is
	Glab       ghCLI  `json:"glab"`
}

var ghRemote = regexp.MustCompile(`github\.com[:/]+([\w.-]+)/([\w.-]+?)(?:\.git)?/?$`)

// repoName turns a folder name into something GitHub accepts.
func repoName(dir string) string {
	n := regexp.MustCompile(`[^A-Za-z0-9._-]+`).ReplaceAllString(filepath.Base(dir), "-")
	n = strings.Trim(n, "-.")
	if n == "" {
		return "project"
	}
	return n
}

func (s *Server) gh(ctx context.Context, bin string, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, bin, args...)
	cmd.Dir = s.root
	cmd.Env = append(os.Environ(), "GH_PROMPT_DISABLED=1", "NO_COLOR=1", "GIT_TERMINAL_PROMPT=0")
	hideWindow(cmd)
	return cmd
}

// gh is the server's, run in the repository.
func (g *repo) gh(ctx context.Context, bin string, args ...string) *exec.Cmd {
	cmd := g.Server.gh(ctx, bin, args...)
	cmd.Dir = g.root
	return cmd
}

func which(names ...string) bool {
	for _, n := range names {
		if _, err := exec.LookPath(n); err == nil {
			return true
		}
	}
	return false
}

// ghInstallCmd is a one-line install for this host's package manager, or "".
func ghInstallCmd() string {
	sudo := "sudo "
	if os.Geteuid() == 0 {
		sudo = ""
	}
	switch {
	case runtime.GOOS == "windows" && which("winget"):
		return "winget install --id GitHub.cli -e --source winget"
	case which("brew"):
		return "brew install gh"
	case runtime.GOOS != "linux":
		return ""
	case which("apt-get"):
		return sudo + "apt-get update && " + sudo + "apt-get install -y gh"
	case which("dnf"):
		return sudo + "dnf install -y gh"
	case which("pacman"):
		return sudo + "pacman -S --noconfirm github-cli"
	case which("zypper"):
		return sudo + "zypper install -y gh"
	case which("apk"):
		return sudo + "apk add github-cli"
	}
	return ""
}

var ghUser = regexp.MustCompile(`(?i)logged in to github\.com (?:account|as) ([\w-]+)`)

func (s *Server) ghStatus() ghCLI {
	st := ghCLI{InstallCmd: ghInstallCmd()}
	bin, err := findClaude(ghBin) // same search as for claude: PATH, then the usual places
	if err != nil {
		return st
	}
	st.Installed = true
	sep := " && "
	if runtime.GOOS == "windows" {
		sep = "; "
	}
	// --git-protocol https plus setup-git lets git push with the same login
	st.LoginCmd = shellQuote(bin) + " auth login --hostname github.com --git-protocol https --web" + sep + shellQuote(bin) + " auth setup-git"
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	out, err := s.gh(ctx, bin, "auth", "status", "--hostname", "github.com").CombinedOutput()
	if err == nil {
		st.LoggedIn = true
		if m := ghUser.FindSubmatch(out); m != nil {
			st.User = string(m[1])
		}
	}
	return st
}

func (g *repo) gitGitHub(c *Conn, _ json.RawMessage) (any, error) {
	if _, err := g.inside(); err != nil {
		return nil, err
	}
	st := g.repoState()
	// what each forge's CLI says, for the ones that matter here: both while
	// there's nowhere to publish yet, else the remote's own
	if st.Forge == "" || st.Forge == "github" {
		st.Gh = g.ghStatus()
	}
	if st.Forge == "" || st.Forge == "gitlab" {
		if st.GitLabHost == "" {
			st.GitLabHost = gitlabHost()
		}
		st.Glab = g.glabStatus(st.GitLabHost)
	}
	return st, nil
}

// repoState is where the folder stands as a repository, and where its remote is.
func (g *repo) repoState() ghState {
	st := ghState{Name: repoName(g.root)}
	top, err := g.git("rev-parse", "--show-toplevel")
	if err != nil {
		return st // not a repository
	}
	st.Repo = true
	if t := strings.TrimSpace(string(top)); !samePath(t, g.root) {
		st.Top = t
	}
	_, err = g.git("rev-parse", "--verify", "--quiet", "HEAD")
	st.HasCommits = err == nil
	r, err := g.git("remote", "get-url", "origin")
	if err != nil {
		// no origin: the only remote, if there's just one
		if names := strings.Fields(string(must(g.git("remote")))); len(names) == 1 {
			r, err = g.git("remote", "get-url", names[0])
		}
	}
	if err == nil {
		st.Remote = strings.TrimSpace(string(r))
		host, path := remoteParts(st.Remote)
		st.Host, st.Forge = host, "other"
		if m := ghRemote.FindStringSubmatch(st.Remote); m != nil {
			st.Forge = "github"
			st.Slug = m[1] + "/" + m[2]
			st.URL = "https://github.com/" + st.Slug
		} else if host != "" && path != "" && forgeOf(host) == "gitlab" {
			st.Forge, st.Slug, st.GitLabHost = "gitlab", path, host
			st.URL = "https://" + host + "/" + path
		}
	}
	return st
}

// must drops an error, for a command whose empty answer will do.
func must(b []byte, _ error) []byte { return b }

func samePath(a, b string) bool {
	ra, e1 := filepath.EvalSymlinks(a)
	rb, e2 := filepath.EvalSymlinks(b)
	if e1 == nil && e2 == nil {
		a, b = ra, rb
	}
	a, b = filepath.Clean(a), filepath.Clean(b)
	if runtime.GOOS == "windows" || runtime.GOOS == "darwin" {
		return strings.EqualFold(a, b)
	}
	return a == b
}

type previewItem struct {
	Path  string `json:"path"`
	Why   string `json:"why"`
	Size  int64  `json:"size,omitempty"`
	Block bool   `json:"block,omitempty"` // GitHub would refuse it: always left out

	secret bool // a key or password by its name
}

type preview struct {
	Files    int           `json:"files"` // not counting the warnings
	Bytes    int64         `json:"bytes"`
	Warnings []previewItem `json:"warnings"`
	More     int           `json:"more,omitempty"` // warnings not listed: left out too
}

const (
	ghWarnSize  = 50 << 20  // GitHub warns
	ghBlockSize = 100 << 20 // GitHub refuses
)

// secretFile says why a file looks like something not to publish, or "".
func secretFile(rel string) string {
	b := strings.ToLower(path.Base(rel))
	switch {
	case b == ".env" || (strings.HasPrefix(b, ".env.") && !strings.Contains(b, "example") && !strings.Contains(b, "sample") && !strings.Contains(b, "template")):
		return "environment file (often has passwords and keys)"
	case strings.HasPrefix(b, "id_rsa") || strings.HasPrefix(b, "id_ed25519") || strings.HasPrefix(b, "id_ecdsa"):
		return "SSH private key"
	case strings.HasSuffix(b, ".pem") || strings.HasSuffix(b, ".key") || strings.HasSuffix(b, ".p12") || strings.HasSuffix(b, ".pfx"):
		return "key or certificate"
	case b == "credentials.json" || b == ".npmrc" || b == ".pypirc" || b == ".netrc" || strings.HasPrefix(b, "service-account"):
		return "may hold credentials"
	}
	return ""
}

// untracked lists the files a first `git add -A` would take: everything not
// ignored by .gitignore files. Outside a repository it uses a throwaway git
// directory, so nothing in the folder changes before you say Publish.
func (g *repo) untracked() ([]string, error) {
	args := []string{"--others", "--cached", "--exclude-standard"}
	if _, err := g.git("rev-parse", "--git-dir"); err == nil {
		return g.lsFiles(args...)
	}
	tmp, err := os.MkdirTemp("", "raylith-preview-*")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(tmp)
	if _, err := g.git("init", "--quiet", "--bare", tmp); err != nil {
		return nil, err
	}
	return g.listed(g.git(append([]string{"--git-dir=" + tmp, "--work-tree=" + g.root, "ls-files", "-z"}, args...)...))
}

// lsFiles lists the repository's files, apart from Raylith's own.
func (g *repo) lsFiles(args ...string) ([]string, error) {
	return g.listed(g.git(append([]string{"ls-files", "-z"}, args...)...))
}

func (g *repo) listed(out []byte, err error) ([]string, error) {
	if err != nil {
		return nil, err
	}
	var files []string
	for _, f := range strings.Split(string(out), "\x00") {
		if f != "" && !strings.HasPrefix(f, ".raylith/") {
			files = append(files, f)
		}
	}
	return files, nil
}

// leaveOut adds paths to the folder's .gitignore (made if needed).
func (g *repo) leaveOut(paths []string) error {
	if len(paths) == 0 {
		return nil
	}
	gi := filepath.Join(g.root, ".gitignore")
	old, _ := os.ReadFile(gi)
	have := map[string]bool{}
	for _, l := range strings.Split(string(old), "\n") {
		have[strings.TrimSpace(l)] = true
	}
	var b bytes.Buffer
	b.Write(old)
	if len(old) > 0 && !bytes.HasSuffix(old, []byte("\n")) {
		b.WriteByte('\n')
	}
	if len(old) > 0 {
		b.WriteByte('\n')
	}
	b.WriteString("# left out when publishing\n")
	for _, p := range paths {
		if _, err := g.resolve(strings.TrimSuffix(p, "/")); err != nil {
			return err
		}
		if strings.Contains(p, "\n") {
			continue // .gitignore can't say it: unstage takes care of it
		}
		line := "/" + strings.NewReplacer("\\", "\\\\", "*", "\\*", "?", "\\?", "[", "\\[", "#", "\\#", "!", "\\!").Replace(p)
		if strings.HasSuffix(p, "node_modules/") {
			line = "node_modules/"
		}
		if !have[line] {
			have[line] = true
			b.WriteString(line + "\n")
		}
	}
	return os.WriteFile(gi, b.Bytes(), 0o644)
}

type publishReq struct {
	Name        string   `json:"name"`
	Private     bool     `json:"private"`
	Description string   `json:"description"`
	Exclude     []string `json:"exclude"`
	Include     []string `json:"include"` // what looks out of place, but should go up after all
	Branch      string   `json:"branch"`  // the first branch of a new repository; "" is main
	Forge       string   `json:"forge"`   // github (the default) or gitlab
}

var validBranch = regexp.MustCompile(`^[A-Za-z0-9._/-]{1,100}$`)

var validRepo = regexp.MustCompile(`^[A-Za-z0-9._-]{1,100}$`)

func (g *repo) gitPublish(c *Conn, raw json.RawMessage) (any, error) {
	req, err := decode[publishReq](raw)
	if err != nil {
		return nil, err
	}
	if !validRepo.MatchString(req.Name) || req.Name == "." || req.Name == ".." {
		return nil, errors.New("use letters, numbers, dots, dashes and underscores for the name")
	}
	gitlab := req.Forge == "gitlab"
	bin, err := findClaude(ghBin)
	if err != nil && !gitlab {
		return nil, errors.New("the GitHub CLI (gh) isn't installed on this host")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	run := runOut

	st, err := g.gitGitHub(c, nil)
	if err != nil {
		return nil, err
	}
	state := st.(ghState)
	switch {
	case state.Top != "":
		return nil, fmt.Errorf("this folder is part of the repository at %s: open that folder to publish it", state.Top)
	case state.Remote != "":
		return nil, fmt.Errorf("this repository already has a remote (%s)", state.Remote)
	case gitlab && !state.Glab.LoggedIn:
		return nil, fmt.Errorf("sign in to GitLab (%s) first", state.GitLabHost)
	case !gitlab && !state.Gh.LoggedIn:
		return nil, errors.New("log in to GitHub first")
	}

	// 1. a repository with a first commit
	if !state.Repo {
		if err := g.initRepo(req.Branch); err != nil {
			return nil, err
		}
	}
	if !state.HasCommits {
		if err := g.firstCommit(ctx, req); err != nil {
			return nil, err
		}
	}

	// 2. the GitHub repository or GitLab project, pushed
	if gitlab {
		if err := g.publishGitLab(ctx, req, state.GitLabHost); err != nil {
			return nil, err
		}
		g.Broadcast("fs.changed", map[string]any{"paths": []string{g.wire(".gitignore")}})
		res, _ := g.gitGitHub(c, nil)
		return res, nil
	}
	vis := "--private"
	if !req.Private {
		vis = "--public"
	}
	args := []string{"repo", "create", req.Name, vis, "--source", ".", "--remote", "origin", "--push"}
	if d := strings.TrimSpace(req.Description); d != "" {
		args = append(args, "--description", d)
	}
	if _, err := run(g.gh(ctx, bin, args...)); err != nil {
		return nil, err
	}
	g.Broadcast("fs.changed", map[string]any{"paths": []string{g.wire(".gitignore")}})
	res, _ := g.gitGitHub(c, nil)
	return res, nil
}

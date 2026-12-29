package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

// Sign-ins with stand-ins for the CLIs, which say what the real ones say.
func loginServer(t *testing.T) (*Server, string) {
	if runtime.GOOS == "windows" {
		t.Skip("shell scripts")
	}
	dir := t.TempDir()
	script := func(name, body string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte("#!/bin/sh\n"+body), 0o755); err != nil {
			t.Fatal(err)
		}
		return p
	}
	claude := script("claude", `[ "$*" = "auth login --claudeai" ] || exit 9
echo "$BROWSER" > "`+dir+`/browser"
printf 'Opening browser to sign in…\nIf the browser didn'"'"'t open, visit:\n\033[4mhttps://claude.ai/oauth/authorize?x=1\033[0m\nPaste code here if prompted > '
read code
[ "$code" = "good#state" ] && echo "Login successful." && exit 0
echo "Couldn't log in: That code wasn't accepted."
exit 1
`)
	gh := script("gh", `case "$*" in
  "auth login --hostname github.com --git-protocol https --web")
    printf '\n! First copy your one-time code: AB12-CD34\nOpen this URL to continue in your web browser: https://github.com/login/device\n' >&2
    while [ ! -f "`+dir+`/approved" ]; do sleep 0.05; done ;;
  "auth setup-git") touch "`+dir+`/git" ;;
  *) exit 9 ;;
esac
`)
	glab := script("glab", `case "$*" in
  "auth login --hostname gitlab.example.org --stdin --git-protocol https --setup-git-credential-helper") cat > "`+dir+`/token" ;;
  "api user --hostname gitlab.example.org")
    [ "$(cat "`+dir+`/token")" = "glpat-good" ] || { echo "401 for $(cat "`+dir+`/token")" >&2; exit 1; }
    echo '{"id":7,"username":"ann"}' ;;
  *) exit 9 ;;
esac
`)
	ghBin, glabBin = gh, glab
	t.Cleanup(func() { ghBin, glabBin = "gh", "glab" })
	s := &Server{root: dir, handlers: map[string]handler{}}
	s.agent = &Agents{srv: s, cfg: AgentConfig{Bin: claude}}
	registerLogin(s)
	return s, dir
}

func ask(s *Server, c *Conn, method string, params map[string]any) (loginPage, error) {
	raw, _ := json.Marshal(params)
	res, err := s.handlers[method](c, raw)
	page, _ := res.(loginPage)
	return page, err
}

func TestClaudeLogin(t *testing.T) {
	s, dir := loginServer(t)
	c := &Conn{}
	claude := func(code string) map[string]any { return map[string]any{"what": "claude", "code": code} }
	for _, try := range []struct{ code, fails string }{{"bad", "Couldn't log in: That code wasn't accepted."}, {" good#state\n", ""}} {
		page, err := ask(s, c, "login.start", claude(""))
		if err != nil || page.URL != "https://claude.ai/oauth/authorize?x=1" || !page.Paste || page.Code != "" {
			t.Fatalf("page %+v, %v", page, err)
		}
		if _, err := ask(s, c, "login.code", claude(try.code)); err != nil {
			t.Fatal(err)
		}
		_, err = ask(s, c, "login.wait", claude(""))
		if (err == nil) != (try.fails == "") || err != nil && err.Error() != try.fails {
			t.Fatalf("%q ended with %v", try.code, err)
		}
	}
	if b, _ := os.ReadFile(filepath.Join(dir, "browser")); strings.TrimSpace(string(b)) != "true" {
		t.Fatalf("a browser would open on the host: BROWSER=%q", b)
	}
	if _, err := ask(s, c, "login.code", claude("two\nlines")); err == nil {
		t.Fatal("two lines are no code")
	}
}

func TestGitHubLogin(t *testing.T) {
	s, dir := loginServer(t)
	c, gh := &Conn{}, map[string]any{"what": "github"}
	page, err := ask(s, c, "login.start", gh)
	if err != nil || page.URL != "https://github.com/login/device" || page.Code != "AB12-CD34" || page.Paste {
		t.Fatalf("page %+v, %v", page, err)
	}
	os.WriteFile(filepath.Join(dir, "approved"), nil, 0o644) // on GitHub's page
	if _, err := ask(s, c, "login.wait", gh); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(dir, "git")); err != nil {
		t.Fatal("git wasn't set up to push with it")
	}
}

func TestGitLabLogin(t *testing.T) {
	s, _ := loginServer(t)
	c := &Conn{}
	req := func(code string) map[string]any {
		return map[string]any{"what": "gitlab", "host": "gitlab.example.org", "code": code}
	}
	page, err := ask(s, c, "login.start", req(""))
	if err != nil || !page.Paste || !strings.HasPrefix(page.URL, "https://gitlab.example.org/-/user_settings/personal_access_tokens?") || !strings.HasSuffix(page.URL, "&scopes=api,write_repository") {
		t.Fatalf("page %+v, %v", page, err)
	}
	// a wrong one can be tried again, and isn't repeated in what's said about it
	if _, err := ask(s, c, "login.code", req("glpat-wrong")); err == nil || strings.Contains(err.Error(), "glpat-wrong") {
		t.Fatalf("a wrong token: %v", err)
	}
	if _, err := ask(s, c, "login.code", req("glpat-good")); err != nil {
		t.Fatal(err)
	}
	if _, err := ask(s, c, "login.wait", req("")); err != nil {
		t.Fatal(err)
	}
	if _, err := ask(s, c, "login.start", map[string]any{"what": "gitlab", "host": "evil.example/x?"}); err == nil {
		t.Fatal("that's no server's name")
	}
}

// Leaving, cancelling or starting over ends the one under way.
func TestLoginEnds(t *testing.T) {
	s, _ := loginServer(t)
	c, gh := &Conn{}, map[string]any{"what": "github"}
	for name, stop := range map[string]func(){
		"stop":  func() { ask(s, c, "login.stop", gh) },
		"leave": func() { s.logins.drop(c) },
		"again": func() { ask(s, c, "login.start", gh) },
	} {
		if _, err := ask(s, c, "login.start", gh); err != nil {
			t.Fatal(err)
		}
		l := s.logins.get(loginKey{c, "github"})
		stop()
		select {
		case <-l.done:
			if l.err == nil {
				t.Fatalf("%s: it ended well", name)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("%s: it's still running", name)
		}
	}
	s.logins.drop(c)
}

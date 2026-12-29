package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os/exec"
	"regexp"
	"runtime"
	"strings"
	"sync"
	"time"
)

// Signing in to Claude, GitHub and GitLab without a terminal. The CLI's own
// sign-in runs here; the app opens the page it names on the computer you're at,
// shows its code or takes the one you got, and hears how it ended:
//
//	login.start {what, host, here} -> {url, code, paste}
//	login.code  {what, code}       the code or token from the page; an error: try another
//	login.wait  {what}             answers once it's over
//	login.stop  {what}
//
// A sign-in belongs to the window that started it and ends with its connection.
type Logins struct {
	mu sync.Mutex
	m  map[loginKey]*login
}

type loginKey struct {
	c    *Conn
	what string
}

type login struct {
	host   string // GitLab's server
	cancel context.CancelFunc
	in     io.Writer // what the CLI reads the code from; nil: it has no use for one
	out    *loginOut
	over   sync.Once
	done   chan struct{}
	err    error // how it ended, once done
}

func (l *login) end(err error) {
	l.over.Do(func() {
		l.err = err
		close(l.done)
		l.cancel()
	})
}

type loginPage struct {
	URL   string `json:"url"`
	Code  string `json:"code,omitempty"` // to enter on the page
	Paste bool   `json:"paste"`          // the page gives a code to paste back
}

const (
	loginLimit    = 15 * time.Minute // as long as the pages' codes last
	loginPageWait = 45 * time.Second
)

func registerLogin(s *Server) {
	s.logins = &Logins{m: map[loginKey]*login{}}
	s.handlers["login.start"] = s.loginStart
	s.handlers["login.code"] = s.loginCode
	s.handlers["login.wait"] = s.loginWait
	s.handlers["login.stop"] = s.loginStop
}

type loginReq struct {
	What string `json:"what"` // claude, github or gitlab
	Host string `json:"host"` // GitLab's server
	Here bool   `json:"here"` // you're at this computer: its browser is yours
	Code string `json:"code"`
}

func (s *Server) loginStart(c *Conn, p json.RawMessage) (any, error) {
	var req loginReq
	if err := json.Unmarshal(p, &req); err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), loginLimit)
	l := &login{host: req.Host, cancel: cancel, out: newLoginOut(), done: make(chan struct{})}
	cmd, err := s.loginCmd(ctx, req)
	if err != nil {
		cancel()
		return nil, err
	}
	if cmd == nil { // GitLab: a token from its own page; glab takes it in loginCode
		s.logins.put(loginKey{c, req.What}, l)
		context.AfterFunc(ctx, func() { l.end(errors.New("the sign-in ran out of time")) })
		return loginPage{URL: tokenPage(req.Host), Paste: true}, nil
	}
	in, err := cmd.StdinPipe()
	if err != nil {
		cancel()
		return nil, err
	}
	l.in = in
	cmd.Stdout, cmd.Stderr = l.out, l.out
	cmd.WaitDelay = 2 * time.Second // a browser it started may hold on to its output
	if err := cmd.Start(); err != nil {
		cancel()
		return nil, err
	}
	s.logins.put(loginKey{c, req.What}, l)
	go func() {
		err := cmd.Wait()
		if errors.Is(err, exec.ErrWaitDelay) {
			err = nil // it ended well; only its output was still held
		}
		switch {
		case err != nil && errors.Is(ctx.Err(), context.DeadlineExceeded):
			err = errors.New("the sign-in ran out of time")
		case err != nil && ctx.Err() != nil:
			err = errors.New("the sign-in was stopped")
		case err != nil:
			if said := l.out.sinceMark(); said != "" {
				err = errors.New(said)
			}
		case req.What == "github":
			err = s.ghSetupGit()
		}
		l.end(err)
	}()
	select {
	case page := <-l.out.page:
		page.Paste = req.What == "claude"
		return page, nil
	case <-l.done:
		if l.err != nil {
			return nil, l.err
		}
		return loginPage{}, nil // nothing to do on any page: login.wait says so too
	case <-time.After(loginPageWait):
		l.end(nil)
		return nil, errors.New("it didn't say which page to sign in on")
	}
}

func (s *Server) loginCmd(ctx context.Context, req loginReq) (*exec.Cmd, error) {
	switch req.What {
	case "claude":
		bin, err := findClaude(s.agent.cfg.Bin)
		if err != nil {
			return nil, errors.New("Claude Code isn't installed on this host")
		}
		cmd := s.agent.claudeCmd(ctx, bin, "auth", "login", "--claudeai")
		if !req.Here && runtime.GOOS != "windows" {
			cmd.Env = append(cmd.Env, "BROWSER=true") // a page opened over there is no use to you
		}
		return cmd, nil
	case "github":
		bin, err := findClaude(ghBin)
		if err != nil {
			return nil, errors.New("GitHub's CLI (gh) isn't installed on this host")
		}
		return s.gh(ctx, bin, "auth", "login", "--hostname", "github.com", "--git-protocol", "https", "--web"), nil
	case "gitlab":
		if _, err := findClaude(glabBin); err != nil {
			return nil, errors.New("GitLab's CLI (glab) isn't installed on this host")
		}
		if !hostName.MatchString(req.Host) {
			return nil, fmt.Errorf("%q isn't a GitLab server's name", req.Host)
		}
		return nil, nil
	}
	return nil, fmt.Errorf("nothing to sign in to called %q", req.What)
}

var hostName = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9.-]*(:\d+)?$`)

// tokenPage is where a GitLab server makes a token, with what glab needs filled in.
func tokenPage(host string) string {
	q := url.Values{"name": {"Raylith"}, "description": {"Publishing and pushing from Raylith"}}
	return "https://" + host + "/-/user_settings/personal_access_tokens?" + q.Encode() + "&scopes=api,write_repository"
}

func (s *Server) loginCode(c *Conn, p json.RawMessage) (any, error) {
	var req loginReq
	if err := json.Unmarshal(p, &req); err != nil {
		return nil, err
	}
	code := strings.TrimSpace(req.Code)
	if code == "" || strings.ContainsAny(code, "\r\n") {
		return nil, errors.New("that isn't a code: it's one line")
	}
	l := s.logins.get(loginKey{c, req.What})
	if l == nil {
		return nil, errNoLogin
	}
	if req.What == "gitlab" {
		if err := s.glabToken(l.host, code); err != nil {
			return nil, errors.New(strings.ReplaceAll(err.Error(), code, "…"))
		}
		l.end(nil)
		return nil, nil
	}
	if l.in == nil {
		return nil, errNoLogin
	}
	l.out.mark()
	if _, err := io.WriteString(l.in, code+"\n"); err != nil {
		return nil, errNoLogin
	}
	return nil, nil
}

var errNoLogin = errors.New("that sign-in is over: start it again")

func (s *Server) loginWait(c *Conn, p json.RawMessage) (any, error) {
	var req loginReq
	if err := json.Unmarshal(p, &req); err != nil {
		return nil, err
	}
	l := s.logins.get(loginKey{c, req.What})
	if l == nil {
		return nil, errNoLogin
	}
	<-l.done
	return nil, l.err
}

func (s *Server) loginStop(c *Conn, p json.RawMessage) (any, error) {
	var req loginReq
	if err := json.Unmarshal(p, &req); err != nil {
		return nil, err
	}
	s.logins.put(loginKey{c, req.What}, nil)
	return nil, nil
}

// glabToken has glab keep the token, for itself and for git's pushes, and
// checks that it works.
func (s *Server) glabToken(host, token string) error {
	bin, err := findClaude(glabBin)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	save := func(more ...string) error {
		cmd := s.gh(ctx, bin, append([]string{"auth", "login", "--hostname", host, "--stdin"}, more...)...)
		cmd.Stdin = strings.NewReader(token + "\n")
		_, err := runOut(cmd)
		return err
	}
	// an older glab has no such option: the sign-in counts for more than the pushes
	if err := save("--git-protocol", "https", "--setup-git-credential-helper"); err != nil {
		if err := save(); err != nil {
			return err
		}
	}
	if _, err := s.glabWho(ctx, bin, host); err != nil {
		return fmt.Errorf("%s didn't take that token: %v", host, err)
	}
	return nil
}

// ghSetupGit lets git push with gh's login.
func (s *Server) ghSetupGit() error {
	bin, err := findClaude(ghBin)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	if _, err := runOut(s.gh(ctx, bin, "auth", "setup-git")); err != nil {
		return fmt.Errorf("signed in, but git isn't set up to push with it: %v", err)
	}
	return nil
}

func (ls *Logins) get(k loginKey) *login {
	ls.mu.Lock()
	defer ls.mu.Unlock()
	return ls.m[k]
}

// put makes l the window's sign-in there, ending the one it had; nil: none.
func (ls *Logins) put(k loginKey, l *login) {
	ls.mu.Lock()
	old := ls.m[k]
	if l != nil {
		ls.m[k] = l
	} else {
		delete(ls.m, k)
	}
	ls.mu.Unlock()
	if old != nil {
		old.cancel()
	}
}

// drop ends the sign-ins of a window that's gone.
func (ls *Logins) drop(c *Conn) {
	ls.mu.Lock()
	defer ls.mu.Unlock()
	for k, l := range ls.m {
		if k.c == c {
			delete(ls.m, k)
			l.cancel()
		}
	}
}

// loginOut is what a CLI's sign-in says. The page comes on its channel, once.
type loginOut struct {
	page chan loginPage

	mu    sync.Mutex
	buf   bytes.Buffer
	from  int // what it said from here on is about how it went
	found bool
}

func newLoginOut() *loginOut { return &loginOut{page: make(chan loginPage, 1)} }

var (
	// colors, cursor moves, and titles or links
	escapes   = regexp.MustCompile(`\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)`)
	loginURL  = regexp.MustCompile(`https://\S+\s`) // with what follows it: all of it is there
	oneTimeRe = regexp.MustCompile(`\b[0-9A-Z]{4}-[0-9A-Z]{4}\b`)
)

func (o *loginOut) Write(b []byte) (int, error) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.buf.Len() < 1<<20 {
		o.buf.Write(b)
	}
	if !o.found {
		text := escapes.ReplaceAllString(o.buf.String(), "")
		if at := loginURL.FindStringIndex(text); at != nil {
			o.found = true
			o.from = o.buf.Len()
			o.page <- loginPage{URL: strings.TrimSpace(text[at[0]:at[1]]), Code: oneTimeRe.FindString(text[:at[0]])}
		}
	}
	return len(b), nil
}

// mark: what it says next answers the code it was just given.
func (o *loginOut) mark() {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.from = o.buf.Len()
}

// sinceMark is what it said since then, without its prompt.
func (o *loginOut) sinceMark() string {
	o.mu.Lock()
	defer o.mu.Unlock()
	text := escapes.ReplaceAllString(string(o.buf.Bytes()[o.from:]), "")
	var said []string
	for _, line := range strings.Split(text, "\n") {
		if _, after, ok := strings.Cut(line, "prompted >"); ok {
			line = after
		}
		if line = strings.TrimSpace(line); line != "" {
			said = append(said, line)
		}
	}
	return strings.Join(said, " ")
}

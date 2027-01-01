package main

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"runtime"
	"slices"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/aymanbagabas/go-pty"
)

// Terms are the project's shells. They're the daemon's, not a connection's: a
// window that goes leaves its shells running, and the next one takes them over
// (term.list, then term.attach, which replays what they showed). A command
// running in one keeps the daemon up as a Claude turn does; a shell sitting at
// its prompt doesn't, so it ends with the daemon's idle exit (state.go).
type Terms struct {
	root string

	openState, openBin string // for `open` and `attach` in them (open.go); "" = there's none

	mu   sync.Mutex
	next int
	m    map[int]*Term
}

// Term is a real shell on a pseudo-terminal: openpty on macOS/Linux, ConPTY on
// Windows 10+.
type Term struct {
	id   int
	pty  pty.Pty
	cmd  *pty.Cmd
	once sync.Once // the pty is closed once

	mu    sync.Mutex // guards what follows, and keeps output in order with a replay
	owner *Conn      // the window showing it; nil: none
	hist  termHistory
	used  bool // something was typed into it: worth keeping when its window goes
	told  bool // what the window was last told: a command is running

	life atomic.Int64 // when it last printed or was typed into (UnixNano)
	seen atomic.Int64 // when a command was last seen running, or something typed
}

const (
	// How long a command may neither print nor be typed to and still keep the
	// daemon up: an editor or an ssh left open isn't work.
	quietLimit = 24 * time.Hour
	// Between two commands of a loop the shell has the terminal for a moment, and
	// one just typed takes a moment to start: neither is the end of the work.
	betweenCommands = 3 * time.Second
	// How long a window with terminals has to answer before another may take them.
	// (A laptop that lost its network leaves a connection nobody hangs up.)
	answerWithin = 5 * time.Second
	// How long a command told to stop has before it's killed.
	stopWithin = time.Second
)

var errNoTerm = errors.New("no such terminal")

func registerTerm(s *Server) {
	s.terms = &Terms{root: s.root, m: map[int]*Term{}}
	s.handlers["term.list"] = s.terms.list
	s.handlers["term.input"] = s.terms.input
	s.handlers["term.resize"] = s.terms.resize
	s.handlers["term.clear"] = s.terms.clear
	s.handlers["term.close"] = s.terms.close
	// term.open and term.attach reply themselves, before the shell's first output (server.go)
}

func defaultShell() (string, []string) {
	if runtime.GOOS == "windows" {
		return "powershell.exe", []string{"-NoLogo"}
	}
	if sh := os.Getenv("SHELL"); sh != "" {
		return sh, []string{"-l"}
	}
	return "/bin/sh", nil
}

// termEnviron is the daemon's environment without the app's own answers to ssh's
// questions (askpass.rs), which show on the hosts screen: in a terminal, ssh asks there.
func termEnviron() []string {
	env := os.Environ()
	if os.Getenv("RAYLITH_ASKPASS") == "" {
		return env // an SSH_ASKPASS here is the user's
	}
	return slices.DeleteFunc(env, func(v string) bool {
		return strings.HasPrefix(v, "SSH_ASKPASS") || strings.HasPrefix(v, "RAYLITH_ASKPASS")
	})
}

// open starts a shell for c's window.
func (ts *Terms) open(c *Conn, reqID int64, raw json.RawMessage) {
	t, err := ts.start(c, raw)
	if err != nil {
		c.send(response{ID: reqID, Error: err.Error()})
		return
	}
	c.send(response{ID: reqID, Result: map[string]any{"id": t.id}})
	c.srv.activity.note("opened a terminal")
	go func() {
		buf := make([]byte, 32<<10)
		for {
			n, err := t.pty.Read(buf)
			if n > 0 {
				t.printed(buf[:n])
			}
			if err != nil {
				return
			}
		}
	}()
	go func() {
		t.cmd.Wait()
		ts.mu.Lock()
		delete(ts.m, t.id)
		ts.mu.Unlock()
		t.shut()
		t.mu.Lock()
		defer t.mu.Unlock()
		if t.owner != nil {
			t.owner.send(event{Event: "term.exit", Data: map[string]any{"id": t.id}})
		}
	}()
}

func (ts *Terms) start(c *Conn, raw json.RawMessage) (*Term, error) {
	p, err := decode[struct {
		Cols, Rows int
		SSH        string // an ssh host to log in to, in place of a shell here
	}](raw)
	if err != nil {
		return nil, err
	}
	name, args := defaultShell()
	if p.SSH != "" {
		if strings.HasPrefix(p.SSH, "-") {
			return nil, fmt.Errorf("%q is not a host", p.SSH) // ssh would take it for an option
		}
		name, args = "ssh", []string{p.SSH}
	}
	// found now: on Windows it would otherwise be looked for in the project
	if name, err = exec.LookPath(name); err != nil {
		return nil, err
	}
	pt, err := pty.New()
	if err != nil {
		return nil, err
	}
	if p.Cols > 0 && p.Rows > 0 {
		pt.Resize(p.Cols, p.Rows)
	}
	cmd := pt.Command(name, args...)
	cmd.Dir = ts.root
	ts.mu.Lock()
	ts.next++
	id := ts.next
	ts.mu.Unlock()
	cmd.Env = append(termEnviron(), "TERM=xterm-256color", "COLORTERM=truecolor")
	if p.SSH == "" {
		cmd.Env = ts.withOpen(cmd.Env, id)
	}
	if err := cmd.Start(); err != nil {
		pt.Close()
		return nil, err
	}
	t := &Term{id: id, pty: pt, cmd: cmd, owner: c}
	t.hist.resize(p.Cols, p.Rows)
	t.life.Store(time.Now().UnixNano())
	ts.mu.Lock()
	ts.m[id] = t
	ts.mu.Unlock()
	if c.gone.Load() { // the window went while the shell started
		ts.detach(c)
	}
	return t, nil
}

// printed notes the shell's output and passes it to the window showing it.
func (t *Term) printed(b []byte) {
	t.life.Store(time.Now().UnixNano())
	t.mu.Lock()
	defer t.mu.Unlock()
	t.hist.add(b)
	if t.owner != nil {
		t.owner.send(event{Event: "term.data", Data: map[string]any{
			"id":   t.id,
			"data": base64.StdEncoding.EncodeToString(b),
		}})
	}
}

func (ts *Terms) all() []*Term {
	ts.mu.Lock()
	defer ts.mu.Unlock()
	out := make([]*Term, 0, len(ts.m))
	for _, t := range ts.m {
		out = append(out, t)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].id < out[j].id })
	return out
}

// mine is terminal id, if c's window shows it.
func (ts *Terms) mine(c *Conn, id int) (*Term, error) {
	ts.mu.Lock()
	t := ts.m[id]
	ts.mu.Unlock()
	if t == nil {
		return nil, errNoTerm
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.owner != c {
		return nil, errNoTerm
	}
	return t, nil
}

// list says which terminals no window shows, oldest first. One whose window
// doesn't answer any more counts.
func (ts *Terms) list(c *Conn, _ json.RawMessage) (any, error) {
	owners := map[*Conn]bool{}
	for _, t := range ts.all() {
		t.mu.Lock()
		if t.owner != nil && t.owner != c {
			owners[t.owner] = true
		}
		t.mu.Unlock()
	}
	var wg sync.WaitGroup
	for o := range owners {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if !o.answers(answerWithin) {
				ts.take(o)
			}
		}()
	}
	wg.Wait()
	free := []map[string]any{}
	for _, t := range ts.all() {
		t.mu.Lock()
		if t.owner == nil {
			free = append(free, map[string]any{"id": t.id})
		}
		t.mu.Unlock()
	}
	return map[string]any{"terminals": free}, nil
}

// take frees the terminals of a window that doesn't answer; should it turn out
// to be there after all, it hears that they're gone.
func (ts *Terms) take(o *Conn) {
	for _, t := range ts.all() {
		t.mu.Lock()
		if t.owner == o {
			t.owner = nil
			go o.send(event{Event: "term.exit", Data: map[string]any{"id": t.id, "taken": true}})
		}
		t.mu.Unlock()
	}
}

// attach gives c's window a terminal none shows: the reply has what it printed
// (and at what size), and its output follows.
func (ts *Terms) attach(c *Conn, reqID int64, raw json.RawMessage) {
	p, err := decode[struct{ ID int }](raw)
	if err != nil {
		c.send(response{ID: reqID, Error: err.Error()})
		return
	}
	ts.mu.Lock()
	t := ts.m[p.ID]
	ts.mu.Unlock()
	if t == nil {
		c.send(response{ID: reqID, Error: errNoTerm.Error()})
		return
	}
	t.mu.Lock()
	if t.owner != nil {
		t.mu.Unlock()
		c.send(response{ID: reqID, Error: "that terminal is in another window"})
		return
	}
	_, t.told = t.foreground()
	t.owner = c
	c.send(response{ID: reqID, Result: map[string]any{"id": t.id, "history": t.hist.replay(), "running": t.told}})
	cut := t.hist.cut
	t.mu.Unlock()
	if c.gone.Load() {
		ts.detach(c)
		return
	}
	if _, running := t.foreground(); running && cut {
		t.redraw()
	}
}

// redraw has a full-screen program paint itself again, by a change of size: the
// start of what it drew is no longer in the history.
func (t *Term) redraw() {
	size := func(less int) {
		t.mu.Lock()
		defer t.mu.Unlock()
		if cols, rows := t.hist.size(); rows > 2 {
			t.pty.Resize(cols, rows-less)
		}
	}
	size(1)
	time.Sleep(100 * time.Millisecond)
	size(0)
}

// detach: c's window is gone. Its shells stay for the next one, but for those
// nothing was ever typed into.
func (ts *Terms) detach(c *Conn) {
	for _, t := range ts.all() {
		t.mu.Lock()
		mine, used := t.owner == c, t.used
		if mine {
			t.owner = nil
		}
		t.mu.Unlock()
		if mine && !used {
			t.kill()
		}
	}
}

func (ts *Terms) input(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		ID   int
		Data string
		Auto bool // the terminal's own answer to a question from the shell, not typing
	}](raw)
	if err != nil {
		return nil, err
	}
	t, err := ts.mine(c, p.ID)
	if err != nil {
		return nil, err
	}
	b, err := base64.StdEncoding.DecodeString(p.Data)
	if err != nil {
		return nil, err
	}
	if !p.Auto {
		now := time.Now().UnixNano()
		t.life.Store(now)
		t.seen.Store(now)
		t.mu.Lock()
		t.used = true
		t.mu.Unlock()
	}
	_, err = t.pty.Write(b)
	return nil, err
}

func (ts *Terms) resize(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ID, Cols, Rows int }](raw)
	if err != nil {
		return nil, err
	}
	t, err := ts.mine(c, p.ID)
	if err != nil {
		return nil, err
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	t.hist.resize(p.Cols, p.Rows)
	return nil, t.pty.Resize(p.Cols, p.Rows)
}

// clear forgets what the terminal showed so far (Cmd+K), so it isn't replayed.
func (ts *Terms) clear(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ID int }](raw)
	if err != nil {
		return nil, err
	}
	t, err := ts.mine(c, p.ID)
	if err != nil {
		return nil, err
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	t.hist.clear()
	return nil, nil
}

func (ts *Terms) close(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ID int }](raw)
	if err != nil {
		return nil, err
	}
	t, err := ts.mine(c, p.ID)
	if err != nil {
		return nil, err
	}
	t.kill()
	return nil, nil
}

// kill ends the shell; what runs in it is hung up on.
func (t *Term) kill() {
	if t.cmd.Process != nil {
		t.cmd.Process.Kill()
	}
	t.shut()
}

func (t *Term) shut() { t.once.Do(func() { t.pty.Close() }) }

func (ts *Terms) killAll() {
	for _, t := range ts.all() {
		t.kill()
	}
}

// foreground is the process group that has the terminal, and whether that's a
// command rather than the shell waiting at its prompt.
func (t *Term) foreground() (int, bool) {
	group, known := foregroundGroup(t.pty)
	if !known { // Windows doesn't say: it's running while it prints
		return 0, time.Since(time.Unix(0, t.life.Load())) < betweenCommands
	}
	return group, group > 0 && group != t.cmd.Process.Pid
}

// working: a command runs in it, and it hasn't sat quiet for a day.
func (t *Term) working() bool {
	now := time.Now()
	_, running := t.foreground()
	t.tell(running)
	if running {
		if now.Sub(time.Unix(0, t.life.Load())) >= quietLimit {
			return false
		}
		t.seen.Store(now.UnixNano())
		return true
	}
	return now.Sub(time.Unix(0, t.seen.Load())) < betweenCommands
}

// tell lets the window know when a command starts or ends: closing it may have to
// stop what's running.
func (t *Term) tell(running bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.owner != nil && t.told != running {
		t.told = running
		t.owner.send(event{Event: "term.running", Data: map[string]any{"id": t.id, "running": running}})
	}
}

// working: a command is running in one of the terminals.
func (ts *Terms) working() bool {
	if ts == nil {
		return false
	}
	some := false
	for _, t := range ts.all() {
		some = t.working() || some // each one asked: it notes what it saw
	}
	return some
}

// stopRunning ends the commands running in the terminals, leaving their shells;
// it returns how many there were.
func (ts *Terms) stopRunning() int {
	var wg sync.WaitGroup
	stopped := 0
	for _, t := range ts.all() {
		group, running := t.foreground()
		if !running {
			continue
		}
		stopped++
		wg.Add(1)
		go func() {
			defer wg.Done()
			if group == 0 {
				t.kill() // Windows: the shell with it
				return
			}
			endGroup(group, false)
			for end := time.Now().Add(stopWithin); time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
				if now, running := t.foreground(); !running || now != group {
					return
				}
			}
			endGroup(group, true)
		}()
	}
	wg.Wait()
	for _, t := range ts.all() {
		t.seen.Store(0) // over, not between two commands
	}
	return stopped
}

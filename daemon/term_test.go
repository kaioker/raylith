package main

import (
	"bufio"
	"bytes"
	"encoding/base64"
	"encoding/json"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// termWindow is an app window as the terminals see it.
type termWindow struct {
	t    *testing.T
	ws   *websocket.Conn
	next int
	out  map[int]string // each terminal's output
	exit map[int]bool
}

func dialTerm(t *testing.T, addr, token string) *termWindow {
	t.Helper()
	ws, _, err := websocket.DefaultDialer.Dial("ws://"+addr+"/ws?token="+token, nil)
	if err != nil {
		t.Fatal(err)
	}
	return &termWindow{t: t, ws: ws, out: map[int]string{}, exit: map[int]bool{}}
}

// read takes one message; the reply to call id, or nil.
func (w *termWindow) read(id int) (json.RawMessage, string, bool) {
	w.t.Helper()
	var m struct {
		ID     int             `json:"id"`
		Result json.RawMessage `json:"result"`
		Error  string          `json:"error"`
		Event  string          `json:"event"`
		Data   json.RawMessage `json:"data"`
	}
	w.ws.SetReadDeadline(time.Now().Add(10 * time.Second))
	if err := w.ws.ReadJSON(&m); err != nil {
		w.t.Fatalf("reading: %v; output so far %v", err, w.out)
	}
	if strings.HasPrefix(m.Event, "term.") {
		var d struct {
			ID   int
			Data string
		}
		json.Unmarshal(m.Data, &d)
		b, _ := base64.StdEncoding.DecodeString(d.Data)
		w.out[d.ID] += string(b)
		if m.Event == "term.exit" {
			w.exit[d.ID] = true
		}
	}
	return m.Result, m.Error, id != 0 && m.ID == id
}

func (w *termWindow) try(method string, params any) (json.RawMessage, string) {
	w.t.Helper()
	w.next++
	w.ws.WriteJSON(map[string]any{"id": w.next, "method": method, "params": params})
	for {
		if res, err, mine := w.read(w.next); mine {
			return res, err
		}
	}
}

func (w *termWindow) call(method string, params any) json.RawMessage {
	w.t.Helper()
	res, err := w.try(method, params)
	if err != "" {
		w.t.Fatalf("%s: %s", method, err)
	}
	return res
}

func (w *termWindow) open() int {
	w.t.Helper()
	var r struct{ ID int }
	json.Unmarshal(w.call("term.open", map[string]int{"cols": 80, "rows": 24}), &r)
	return r.ID
}

func (w *termWindow) typed(id int, s string) {
	w.t.Helper()
	w.call("term.input", map[string]any{"id": id, "data": base64.StdEncoding.EncodeToString([]byte(s))})
}

func (w *termWindow) until(id int, want string) {
	w.t.Helper()
	for !strings.Contains(w.out[id], want) {
		w.read(0)
	}
}

func (w *termWindow) free() []int {
	w.t.Helper()
	var r struct{ Terminals []struct{ ID int } }
	json.Unmarshal(w.call("term.list", nil), &r)
	ids := []int{}
	for _, t := range r.Terminals {
		ids = append(ids, t.ID)
	}
	return ids
}

func (w *termWindow) attach(id int) string {
	w.t.Helper()
	var r struct {
		History []struct {
			Cols, Rows int
			Data       string
		}
	}
	json.Unmarshal(w.call("term.attach", map[string]int{"id": id}), &r)
	all := ""
	for _, h := range r.History {
		b, _ := base64.StdEncoding.DecodeString(h.Data)
		all += string(b)
	}
	return all
}

func termServer(t *testing.T) (*Server, func() *termWindow) {
	t.Setenv("SHELL", "/bin/sh")
	s := NewServer(t.TempDir(), "tok", AgentConfig{Bin: "no-claude", CodexBin: "no-codex"})
	h := httptest.NewServer(s)
	t.Cleanup(func() { s.terms.killAll(); h.CloseClientConnections(); h.Close() })
	return s, func() *termWindow { return dialTerm(t, h.Listener.Addr().String(), "tok") }
}

// Each system's own shell starts, in the project: not with a program of its name there.
func TestTheShellStarts(t *testing.T) {
	s, window := termServer(t)
	if err := os.WriteFile(filepath.Join(s.root, "powershell.exe"), []byte("not it"), 0o755); err != nil {
		t.Fatal(err)
	}
	w := window()
	id := w.open()
	sum := "$((6*7))"
	if runtime.GOOS == "windows" {
		sum = "$(6*7)"
	}
	w.typed(id, "echo raylith-"+sum+"\r")
	w.until(id, "raylith-42")
	w.typed(id, "echo $PWD\r")
	w.until(id, filepath.Base(s.root))
}

func TestShellsOutliveTheirWindow(t *testing.T) {
	s, window := termServer(t)
	a := window()
	one, two, untouched := a.open(), a.open(), a.open()
	a.typed(one, "X=kept; echo one-$((40+2))\n")
	a.until(one, "one-42")
	a.typed(two, "echo two-$((1+1))\n")
	a.until(two, "two-2")

	// another window doesn't get them while this one's there
	b := window()
	go func() { // a's app reads all along, so it answers pings
		for {
			if _, _, err := a.ws.ReadMessage(); err != nil {
				return
			}
		}
	}()
	if ids := b.free(); len(ids) != 0 {
		t.Fatalf("offered %v, on show in another window", ids)
	}
	if _, err := b.try("term.input", map[string]any{"id": one, "data": ""}); err == "" {
		t.Fatal("typed into another window's terminal")
	}
	if _, err := b.try("term.attach", map[string]int{"id": one}); err == "" {
		t.Fatal("took another window's terminal")
	}

	a.ws.Close()
	waitFor(t, "the untouched shell to go", func() bool { return len(s.terms.all()) == 2 })
	if ids := b.free(); len(ids) != 2 || ids[0] != one || ids[1] != two {
		t.Fatalf("left %v, want %v (not %d, never used)", ids, []int{one, two}, untouched)
	}
	if got := b.attach(one); !strings.Contains(got, "one-42") {
		t.Fatalf("replayed %q", got)
	}
	// the same shell, and only its own output
	b.typed(one, "echo still-$X\n")
	b.until(one, "still-kept")
	if len(b.free()) != 1 {
		t.Fatal("still offered once taken")
	}
	// cleared, it doesn't come back
	b.call("term.clear", map[string]int{"id": one})
	b.typed(one, "echo last-$((3+4))\n")
	b.until(one, "last-7")
	b.ws.Close()
	c := window()
	waitFor(t, "both to be free again", func() bool { return len(c.free()) == 2 })
	if got := c.attach(one); strings.Contains(got, "one-42") || !strings.Contains(got, "last-7") {
		t.Fatalf("after clearing, replayed %q", got)
	}
	b = c
	b.call("term.close", map[string]int{"id": one})
	for !b.exit[one] {
		b.read(0)
	}
}

func TestATermOfAWindowThatDoesNotAnswer(t *testing.T) {
	_, window := termServer(t)
	a := window()
	id := a.open()
	a.typed(id, "echo here\n")
	a.until(id, "here")
	// a reads nothing more, like a laptop that lost its network
	b := window()
	b.ws.SetReadDeadline(time.Now().Add(20 * time.Second))
	if ids := b.free(); len(ids) != 1 || ids[0] != id {
		t.Fatalf("offered %v", ids)
	}
	b.attach(id)
}

func TestOnlyARunningCommandIsWork(t *testing.T) {
	s, window := termServer(t)
	w := window()
	id := w.open()
	w.typed(id, "echo ready-$((1+1))\n")
	w.until(id, "ready-2")
	waitFor(t, "the prompt to count as idle", func() bool { return !s.terms.working() })
	w.typed(id, "sleep 300\n")
	time.Sleep(betweenCommands + 500*time.Millisecond) // past what typing alone counts for
	term := s.terms.all()[0]
	if !s.terms.working() {
		t.Fatal("a running command isn't work")
	}
	if s.watchTerms(); s.idle() {
		t.Fatal("idle with a command running")
	}
	// quiet for a day: an editor left open
	term.life.Store(time.Now().Add(-quietLimit - time.Minute).UnixNano())
	term.seen.Store(0)
	if s.terms.working() {
		t.Fatal("a command quiet for a day is still work")
	}
	term.life.Store(time.Now().UnixNano())
	// stopped: the command ends, the shell stays
	if n := s.terms.stopRunning(); n != 1 {
		t.Fatalf("stopped %d", n)
	}
	if s.terms.working() {
		t.Fatal("still working once stopped")
	}
	w.typed(id, "echo after-$((2+2))\n")
	w.until(id, "after-4")
	// one that won't stop when asked
	w.typed(id, "sh -c 'trap \"\" TERM; echo stubborn; while :; do sleep 1; done'\n")
	w.until(id, "\nstubborn")
	s.terms.stopRunning()
	waitFor(t, "it to be killed", func() bool { _, on := term.foreground(); return !on })
}

func TestTermHistory(t *testing.T) {
	var h termHistory
	h.resize(80, 24)
	h.resize(100, 30) // nothing printed at the first size
	h.add([]byte("a\r\n"))
	h.resize(100, 30)
	h.resize(60, 20)
	h.add([]byte("b"))
	if len(h.segs) != 2 || h.segs[0].cols != 100 || h.segs[1].cols != 60 {
		t.Fatalf("%+v", h.segs)
	}

	// a full-screen program: its screen, no cursor, paste brackets switched on and off again
	h = termHistory{}
	h.resize(80, 24)
	h.add([]byte("\x1b[?1049h\x1b[?1;2004h\x1b[?25l\x1b[?2004l"))
	line := []byte("\x1b[31m" + strings.Repeat("x", 90) + "\x1b[0m\r\n")
	for h.add(line); !h.cut; h.add(line) {
	}
	if h.bytes > termKeep || h.bytes < termKeep-200 {
		t.Fatalf("kept %d bytes", h.bytes)
	}
	total := 0
	for _, s := range h.segs {
		total += len(s.data)
	}
	if total != h.bytes {
		t.Fatalf("counted %d of %d", h.bytes, total)
	}
	if got := string(h.before()); got != "\x1b[?1h\x1b[?25l\x1b[?1049h" {
		t.Fatalf("modes %q", got)
	}
	if first := h.segs[0].data; !bytes.HasPrefix(first, []byte("\x1b[")) {
		t.Fatalf("starts in the middle: %q", first[:10])
	}
	// a huge chunk with nowhere to cut
	h.add(bytes.Repeat([]byte("y"), termKeep*2))
	if h.bytes > termKeep {
		t.Fatalf("kept %d bytes", h.bytes)
	}
}

// A real raylithd: a command keeps it running with no window, and says so in
// the state file; a shell at its prompt doesn't.
func TestIdleExitWaitsForACommand(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "raylithd")
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	root := filepath.Join(dir, "project")
	os.MkdirAll(root, 0o755)
	state := filepath.Join(dir, "own", "daemon.json")
	cmd := exec.Command(bin, "-root", root, "-state", state, "-idle-exit", "1s", "-claude", "no-claude", "-codex", "no-codex")
	cmd.Env = append(os.Environ(), "HOME="+dir, "SHELL=/bin/sh")
	out, _ := cmd.StdoutPipe()
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer cmd.Process.Kill()
	line, err := bufio.NewReader(out).ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	var ready struct{ Addr, Token string }
	json.Unmarshal([]byte(line), &ready)
	done := make(chan struct{})
	go func() { cmd.Wait(); close(done) }()

	w := dialTerm(t, ready.Addr, ready.Token)
	id := w.open()
	w.typed(id, "sleep 8; echo finished > done.txt\n")
	time.Sleep(1500 * time.Millisecond)
	if b, _ := os.ReadFile(state); !strings.Contains(string(b), `"busy":true`) {
		t.Fatalf("the state file doesn't say it's busy: %s", b)
	}
	w.ws.Close()
	select {
	case <-done:
		t.Fatal("exited with a command running")
	case <-time.After(5 * time.Second):
	}
	select {
	case <-done:
	case <-time.After(15 * time.Second):
		t.Fatal("still running long after the command ended")
	}
	if b, _ := os.ReadFile(filepath.Join(root, "done.txt")); string(b) != "finished\n" {
		t.Fatalf("the command didn't get to its end: %q", b)
	}
	if _, err := os.Stat(state); !os.IsNotExist(err) {
		t.Error("left the state file behind")
	}
}

// A host that can't have raylithd gets a terminal with ssh to it, whose questions are
// asked right there.
func TestATermCanBeSSH(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("the stand-in ssh is a shell script")
	}
	bin := t.TempDir()
	script := "#!/bin/sh\necho \"to=$* askpass=[$SSH_ASKPASS$SSH_ASKPASS_REQUIRE$RAYLITH_ASKPASS]\"\nread x\n"
	if err := os.WriteFile(filepath.Join(bin, "ssh"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	t.Setenv("SSH_ASKPASS", "/app")
	t.Setenv("SSH_ASKPASS_REQUIRE", "force")
	t.Setenv("RAYLITH_ASKPASS", "127.0.0.1:1 token")
	_, window := termServer(t)
	w := window()
	var r struct{ ID int }
	json.Unmarshal(w.call("term.open", map[string]any{"cols": 80, "rows": 24, "ssh": "firewall"}), &r)
	w.until(r.ID, "to=firewall askpass=[]")
	if _, err := w.try("term.open", map[string]any{"cols": 80, "rows": 24, "ssh": "-oProxyCommand=x"}); !strings.Contains(err, "not a host") {
		t.Fatalf("an option was taken for a host: %q", err)
	}
}

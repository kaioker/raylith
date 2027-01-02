package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// keeper is a host with stand-ins for both agents, where conversations are kept.
type keeper struct {
	t              *testing.T
	a              *Agents
	log, claudeDir string
}

func newKeeper(t *testing.T) *keeper {
	t.Helper()
	dir := t.TempDir()
	k := &keeper{t: t, log: filepath.Join(dir, "agents.log"), claudeDir: filepath.Join(dir, "claude")}
	t.Setenv("RAYLITH_FAKE_ACP", "1")
	t.Setenv("RAYLITH_FAKE_LOG", k.log)
	t.Setenv("OPENAI_API_KEY", "test")
	t.Setenv("CODEX_API_KEY", "")
	t.Setenv("CLAUDE_CONFIG_DIR", k.claudeDir)
	k.a = k.daemon(&Server{root: t.TempDir(), own: filepath.Join(dir, "own")})
	return k
}

func (k *keeper) daemon(srv *Server) *Agents {
	k.t.Helper()
	exe, err := os.Executable()
	if err != nil {
		k.t.Fatal(err)
	}
	srv.agent = NewAgents(srv, AgentConfig{Bin: exe, CodexBin: exe})
	k.t.Cleanup(srv.agent.StopAll)
	return srv.agent
}

// restart is another daemon on the same project, after this one has exited.
func (k *keeper) restart() {
	k.t.Helper()
	open := filepath.Join(k.a.srv.own, "open.json")
	k.a.saveOpen(open)
	k.a.StopAll()
	k.a = k.daemon(&Server{root: k.a.srv.root, own: k.a.srv.own})
	k.a.reopen(open)
}

func (k *keeper) send(s *Session, text string) {
	k.t.Helper()
	if _, err := k.a.handleSend(s, nil, json.RawMessage(fmt.Sprintf(`{"text":%q}`, text))); err != nil {
		k.t.Fatal(err)
	}
	waitFor(k.t, "the turn to end", func() bool { return !s.Info().Busy })
}

func (k *keeper) close(s *Session) {
	k.t.Helper()
	if _, err := k.a.handleClose(s, nil, nil); err != nil {
		k.t.Fatal(err)
	}
}

func (k *keeper) past() []PastSession {
	k.t.Helper()
	p, err := k.a.handlePast(nil, nil)
	if err != nil {
		k.t.Fatal(err)
	}
	return p.([]PastSession)
}

func (k *keeper) reopen(id string) *Session {
	k.t.Helper()
	s, err := k.a.resume(id, agentKept{})
	if err != nil {
		k.t.Fatal(err)
	}
	return s
}

func (k *keeper) switchTo(s *Session, agent string) {
	k.t.Helper()
	if err := k.a.switchAgent(s, agent, nil); err != nil {
		k.t.Fatal(err)
	}
}

// claudeKeeps writes the session file Claude Code would have by now.
func (k *keeper) claudeKeeps(id string) string {
	k.t.Helper()
	dir := k.a.projectDirs()[0]
	if err := os.MkdirAll(dir, 0o755); err != nil {
		k.t.Fatal(err)
	}
	path := filepath.Join(dir, id+".jsonl")
	line := `{"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"fix the bug"}}` + "\n"
	if err := os.WriteFile(path, []byte(line), 0o600); err != nil {
		k.t.Fatal(err)
	}
	return path
}

// told is the conversation as a window is given it, without the session's id.
func told(t *testing.T, s *Session) string {
	t.Helper()
	s.a.hmu.Lock()
	defer s.a.hmu.Unlock()
	var out []string
	for _, ev := range s.history {
		b, err := json.Marshal(ev)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(b), s.ID) {
			t.Errorf("an event of another session: %s", b)
		}
		var any map[string]any
		json.Unmarshal(b, &any)
		b, _ = json.Marshal(any) // the keys in one order
		out = append(out, strings.ReplaceAll(string(b), s.ID, "SID"))
	}
	return strings.Join(out, "\n")
}

func TestCodexConversationOpensAgain(t *testing.T) {
	k := newKeeper(t)
	s := k.a.create(agentCodex, "", "read-only", "gpt-5-mini")
	k.close(s)
	if p := k.past(); len(p) != 0 {
		t.Fatalf("nothing was said, and it's kept: %+v", p)
	}
	s = k.a.create(agentCodex, "", "read-only", "gpt-5-mini")
	k.send(s, "quick: fix the bug")
	was := told(t, s)
	if got := k.past(); len(got) != 0 {
		t.Fatalf("listed while it's open: %+v", got)
	}
	k.close(s)
	p := k.past()
	if len(p) != 1 || p[0].Title != "quick: fix the bug" || p[0].Agent != agentCodex {
		t.Fatalf("past: %+v", p)
	}

	s2 := k.reopen(p[0].ClaudeID)
	if again := k.reopen(p[0].ClaudeID); again != s2 {
		t.Error("opened twice")
	}
	if got := told(t, s2); got != was {
		t.Errorf("came back as\n%s\nnot\n%s", got, was)
	}
	info := s2.Info()
	if info.Agent != agentCodex || info.Model != "gpt-5-mini" || info.Mode != "" || info.Running || info.ClaudeID != p[0].ClaudeID {
		t.Errorf("reopened as %+v (its mode is never kept)", info)
	}
	k.send(s2, "quick: and the other one")
	if got := lastLine(t, k.log, "codex loads: "); got != "codex loads: t1" {
		t.Errorf("Codex didn't go on with its own thread: %q", got)
	}
	if got := lastLine(t, k.log, "codex got: "); strings.Contains(got, "earlier-conversation") {
		t.Errorf("Codex has its thread, and was told it all again: %s", got)
	}
	now := told(t, s2)
	if !strings.HasPrefix(now, was) || strings.Contains(now, "Replayed.") || strings.Count(now, `"n":2`) != 1 {
		t.Errorf("went on as\n%s", now)
	}

	k.restart() // what was open is open again, with its mode this time
	all := k.a.all()
	if len(all) != 1 || told(t, all[0]) != now {
		t.Fatalf("after a restart: %d open", len(all))
	}
	if info := all[0].Info(); info.Mode == "" || info.Agent != agentCodex {
		t.Errorf("after a restart: %+v", info)
	}
}

func TestSwitchedConversationOpensAgainWhole(t *testing.T) {
	k := newKeeper(t)
	s := k.a.create("", "", "", "")
	k.send(s, "fix the bug")
	file := k.claudeKeeps("c1")
	if _, err := os.Stat(k.a.convDir()); !os.IsNotExist(err) {
		t.Fatal("kept a conversation that was only Claude's")
	}
	k.switchTo(s, agentCodex)
	k.send(s, "quick: check it")
	if _, err := k.a.handleRename(s, nil, json.RawMessage(`{"title":"The bug"}`)); err != nil {
		t.Fatal(err)
	}
	was := told(t, s)
	k.close(s)
	p := k.past()
	if len(p) != 1 || p[0].Title != "The bug" {
		t.Fatalf("Claude's part should be hidden behind the whole: %+v", p)
	}

	s = k.reopen("c1") // by Claude's name for it, as an older note has it
	if got := told(t, s); got != was || !strings.Contains(got, "Claude fixed it.") || !strings.Contains(got, "Codex did it.") {
		t.Fatalf("came back as\n%s", got)
	}
	if !s.Info().Switched {
		t.Error("forgot that it was switched: it could be rewound")
	}
	k.switchTo(s, "")
	k.send(s, "back to you")
	got := lastLine(t, k.log, "claude got: ")
	if !strings.Contains(got, "User: quick: check it") || strings.Contains(got, "fix the bug") {
		t.Errorf("Claude should hear only what it missed: %s", got)
	}
	if args := lastLine(t, k.log, "claude args: "); !strings.Contains(args, "--resume c1") {
		t.Errorf("Claude started afresh: %s", args)
	}

	// Claude Code cleared out its old files: it's told everything, and isn't asked for that one
	k.close(s)
	if err := os.Remove(file); err != nil {
		t.Fatal(err)
	}
	s = k.reopen(p[0].ClaudeID)
	k.send(s, "still there?")
	if got := lastLine(t, k.log, "claude got: "); !strings.Contains(got, "User: fix the bug") || !strings.Contains(got, "User: back to you") {
		t.Errorf("Claude, with its file gone, wasn't told it all: %s", got)
	}
	if args := lastLine(t, k.log, "claude args: "); strings.Contains(args, "--resume") {
		t.Errorf("asked Claude for a conversation it no longer has: %s", args)
	}
}

func TestCodexThatForgotIsToldAgain(t *testing.T) {
	k := newKeeper(t)
	s := k.a.create(agentCodex, "", "", "")
	k.send(s, "quick: fix the bug")
	k.close(s)
	t.Setenv("RAYLITH_FAKE_FORGETS", "1")
	s = k.reopen(k.past()[0].ClaudeID)
	k.send(s, "quick: go on")
	got := lastLine(t, k.log, "codex got: ")
	if !strings.Contains(got, "User: quick: fix the bug") || strings.Count(got, "quick: go on") != 1 {
		t.Errorf("told: %s", got)
	}
	k.send(s, "quick: once more")
	if got := lastLine(t, k.log, "codex got: "); strings.Contains(got, "earlier-conversation") {
		t.Errorf("told twice: %s", got)
	}
}

func TestClosedWhileAskingAndCutShort(t *testing.T) {
	k := newKeeper(t)
	s := k.a.create(agentCodex, "", "", "")
	if err := k.a.codexSend(s, "hi", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the permission prompt", func() bool { return s.Info().Waiting })
	k.close(s)
	path := filepath.Join(k.a.convDir(), s.ID)
	f, err := os.OpenFile(path+".jsonl", os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	f.WriteString(`{"event":"agent","data":{"si`) // the server went down here
	f.Close()

	s = k.reopen(s.ID)
	if got := told(t, s); strings.Count(got, `"agent.permission.resolved"`) != 1 {
		t.Errorf("the question is still open:\n%s", got)
	}
	k.send(s, "quick: go on")
	was := told(t, s)
	k.close(s)
	if s = k.reopen(s.keptID); told(t, s) != was {
		t.Errorf("after mending, came back as\n%s\nnot\n%s", told(t, s), was)
	}
}

func TestConversationsStayPrivateAndMend(t *testing.T) {
	k := newKeeper(t)
	s := k.a.create(agentCodex, "", "", "")
	k.send(s, "quick: one")
	for path, want := range map[string]os.FileMode{k.a.convDir(): 0o700, filepath.Join(k.a.convDir(), s.ID+".json"): 0o600, filepath.Join(k.a.convDir(), s.ID+".jsonl"): 0o600} {
		if st, err := os.Stat(path); err != nil || os.PathSeparator == '/' && st.Mode().Perm() != want {
			t.Errorf("%s: %v %v", path, st, err)
		}
	}
	// removed under it: written anew, whole
	if err := os.RemoveAll(k.a.convDir()); err != nil {
		t.Fatal(err)
	}
	k.send(s, "quick: two")
	was := told(t, s)
	k.close(s)
	if s = k.reopen(s.ID); told(t, s) != was {
		t.Errorf("came back as\n%s", told(t, s))
	}
	// one that can't be written doesn't stop the conversation
	k.close(s)
	os.RemoveAll(k.a.convDir())
	os.WriteFile(k.a.convDir(), nil, 0o600)
	s = k.a.create(agentCodex, "", "", "")
	k.send(s, "quick: three")
	if !strings.Contains(told(t, s), "Codex did it.") {
		t.Error("no answer")
	}
}

func TestLongConversationLosesItsOldest(t *testing.T) {
	dir := t.TempDir()
	a := NewAgents(&Server{root: t.TempDir(), own: dir}, AgentConfig{})
	a.srv.agent = a
	s := a.create(agentCodex, "", "", "")
	big := strings.Repeat("x", 100<<10)
	for i := 1; i <= 100; i++ {
		a.emit(s, "agent.user", &UserMsg{Sid: s.ID, N: i, Text: big}, true)
	}
	s.mu.Lock()
	s.caughtUp[""] = 90
	s.mu.Unlock()
	a.broadcastStatus(s)
	st, err := os.Stat(filepath.Join(a.convDir(), s.ID+".jsonl"))
	if err != nil || st.Size() > convMax+200<<10 {
		t.Fatalf("%v %v", st, err)
	}
	if _, err := a.handleClose(s, nil, nil); err != nil {
		t.Fatal(err)
	}
	s, err = a.resume(s.ID, agentKept{})
	if err != nil {
		t.Fatal(err)
	}
	if n := len(s.history); n < 55 || n > 85 || !s.truncated || s.userCount != 100 {
		t.Fatalf("%d messages, cut %v, last is %d", n, s.truncated, s.userCount)
	}
	// Claude had heard up to message 90, wherever that is now
	if u := s.history[s.caughtUp[""]].Data.(*UserMsg); u.N != 91 {
		t.Errorf("Claude would hear from message %d on, not 91", u.N)
	}
}

func TestOldConversationsGo(t *testing.T) {
	dir, now := t.TempDir(), time.Now()
	add := func(id string, age time.Duration, size int) {
		t.Helper()
		b, _ := json.Marshal(keptAbout{Title: id, Agent: agentCodex, Updated: now.Add(-age).UnixMilli()})
		if os.WriteFile(filepath.Join(dir, id+".json"), b, 0o600) != nil || os.WriteFile(filepath.Join(dir, id+".jsonl"), make([]byte, size), 0o600) != nil {
			t.Fatal("writing")
		}
	}
	const day = 24 * time.Hour
	add("new", day, 30<<20)
	add("toobig", 2*day, 30<<20)
	add("small", 3*day, 1000)
	add("old", 91*day, 10)
	add("oldopen", 92*day, 10)
	half := filepath.Join(dir, "half.jsonl")
	os.WriteFile(half, []byte("x"), 0o600)
	os.Chtimes(half, now.Add(-2*day), now.Add(-2*day))
	os.WriteFile(filepath.Join(dir, "my notes.txt"), []byte("x"), 0o600)
	dropOldConvs(dir, map[string]bool{"oldopen": true}, now)
	var left []string
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		left = append(left, e.Name())
	}
	if got, want := strings.Join(left, " "), "my notes.txt new.json new.jsonl oldopen.json oldopen.jsonl small.json small.jsonl"; got != want {
		t.Errorf("left %s\nwant %s", got, want)
	}
}

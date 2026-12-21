package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// fakeLog notes what a fake agent was given, for the test to read.
func fakeLog(line string) {
	path := os.Getenv("RAYLITH_FAKE_LOG")
	if path == "" {
		return
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		return
	}
	defer f.Close()
	fmt.Fprintln(f, line)
}

// fakeClaude answers stream-json like `claude -p`: each message gets a reply.
func fakeClaude() {
	fakeLog("claude args: " + strings.Join(os.Args[1:], " "))
	in := bufio.NewScanner(os.Stdin)
	in.Buffer(make([]byte, 1<<20), 1<<20)
	out := json.NewEncoder(os.Stdout)
	for n := 1; in.Scan(); {
		var m struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Message   struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if json.Unmarshal(in.Bytes(), &m) != nil {
			continue
		}
		switch m.Type {
		case "control_request":
			out.Encode(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": m.RequestID, "response": map[string]any{}}})
		case "user":
			fakeLog("claude got: " + string(m.Message.Content))
			id := fmt.Sprint(n)
			n++
			out.Encode(map[string]any{"type": "system", "subtype": "init", "session_id": "c1", "model": "fake", "permissionMode": "default"})
			out.Encode(map[string]any{"type": "user", "isReplay": true, "session_id": "c1", "uuid": "u" + id, "message": map[string]any{"role": "user", "content": m.Message.Content}})
			out.Encode(map[string]any{"type": "assistant", "session_id": "c1", "uuid": "a" + id, "message": map[string]any{"role": "assistant", "content": []any{map[string]any{"type": "text", "text": "Claude fixed it."}}}})
			out.Encode(map[string]any{"type": "result", "subtype": "success", "session_id": "c1"})
		}
	}
}

// lastLine is the latest log line starting with prefix.
func lastLine(t *testing.T, path, prefix string) string {
	t.Helper()
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	found := ""
	for _, l := range strings.Split(string(b), "\n") {
		if strings.HasPrefix(l, prefix) {
			found = l
		}
	}
	return found
}

func TestSwitchAgents(t *testing.T) {
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	logPath := filepath.Join(t.TempDir(), "agents.log")
	t.Setenv("RAYLITH_FAKE_ACP", "1")
	t.Setenv("RAYLITH_FAKE_LOG", logPath)
	t.Setenv("OPENAI_API_KEY", "test")
	t.Setenv("CODEX_API_KEY", "")
	srv := &Server{root: t.TempDir()}
	a := NewAgents(srv, AgentConfig{Bin: exe, CodexBin: exe})
	srv.agent = a
	s := a.create("", "", "", "")
	t.Cleanup(s.Stop)
	send := func(text string) {
		t.Helper()
		if _, err := a.handleSend(s, nil, json.RawMessage(fmt.Sprintf(`{"text":%q}`, text))); err != nil {
			t.Fatal(err)
		}
		waitFor(t, "the turn to end", func() bool { return !s.Info().Busy })
	}
	config := func(raw string) SessionInfo {
		t.Helper()
		info, err := a.handleConfig(s, nil, json.RawMessage(raw))
		if err != nil {
			t.Fatal(err)
		}
		return info.(SessionInfo)
	}

	send("fix the bug")
	if got := lastLine(t, logPath, "claude got: "); strings.Contains(got, "earlier-conversation") {
		t.Fatalf("Claude, first, was told a story: %s", got)
	}

	if info := config(`{"agent":"codex","model":"gpt-5-mini"}`); info.Agent != agentCodex || info.Model != "gpt-5-mini" {
		t.Fatalf("after the switch: %+v", info)
	}
	send("quick: carry on")
	got := lastLine(t, logPath, "codex got: ")
	for _, want := range []string{"You (Codex) are taking over", "User: fix the bug", "Claude: Claude fixed it.", "quick: carry on"} {
		if !strings.Contains(got, want) {
			t.Errorf("Codex wasn't told %q: %s", want, got)
		}
	}
	if m := s.Info().Model; m != "gpt-5-mini" {
		t.Errorf("Codex runs %q, not the model picked with the switch", m)
	}

	if info := config(`{"agent":""}`); info.Agent != "" || info.Mode != "default" {
		t.Fatalf("back to Claude: %+v", info)
	}
	send("back to you")
	got = lastLine(t, logPath, "claude got: ")
	if !strings.Contains(got, "Codex: Codex did it.") || !strings.Contains(got, "User: quick: carry on") || strings.Contains(got, "fix the bug") {
		t.Errorf("Claude should hear only what it missed: %s", got)
	}
	if args := lastLine(t, logPath, "claude args: "); !strings.Contains(args, "--resume c1") {
		t.Errorf("Claude started afresh, not on its own conversation: %s", args)
	}
	send("thanks")
	if got := lastLine(t, logPath, "claude got: "); strings.Contains(got, "earlier-conversation") {
		t.Errorf("told the story twice: %s", got)
	}
	if _, err := a.handleRewind(s, nil, json.RawMessage(`{"uuid":"u1"}`)); err == nil {
		t.Error("rewound a conversation that has talked to Codex")
	}
}

func TestSwitchWaitsForTheTurn(t *testing.T) {
	a, s := newCodexTest(t, "")
	if err := a.codexSend(s, "hi", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the permission prompt", func() bool { return s.Info().Waiting })
	if err := a.switchAgent(s, "", nil); err == nil || !strings.Contains(err.Error(), "wait for this turn") {
		t.Fatalf("switched mid-turn: %v", err)
	}
	if err := a.switchAgent(s, "gpt", nil); err == nil {
		t.Fatal("switched to an agent there isn't")
	}
}

func TestHandoffNoteKeepsTheLatest(t *testing.T) {
	events := []event{}
	for i := 0; i < 2000; i++ {
		events = append(events, event{Event: "agent.user", Data: &UserMsg{Text: fmt.Sprintf("message %d %s", i, strings.Repeat("x", 40))}})
	}
	note := handoffNote(events, "Claude", "Codex")
	if len(note) > handoffMax+1024 || !strings.Contains(note, "message 1999") || strings.Contains(note, "message 0 ") || !strings.Contains(note, "left out") {
		t.Fatalf("note of %d bytes, latest kept? %v", len(note), strings.Contains(note, "message 1999"))
	}
}

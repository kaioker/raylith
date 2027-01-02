package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

// The test binary doubles as a fake codex-acp: run with RAYLITH_FAKE_ACP=1 it
// speaks the Agent Client Protocol on stdin and stdout; given Claude Code's
// arguments as well, it is a fake claude (switch_test.go).
func TestMain(m *testing.M) {
	if os.Getenv("RAYLITH_FAKE_ACP") == "1" {
		if slices.Contains(os.Args, "--input-format") {
			fakeClaude()
		} else {
			fakeACP()
		}
		os.Exit(0)
	}
	os.Exit(m.Run())
}

type fakeAgent struct {
	in  *bufio.Scanner
	out *json.Encoder
}

func (f *fakeAgent) send(v map[string]any) {
	v["jsonrpc"] = "2.0"
	f.out.Encode(v)
}

func (f *fakeAgent) update(u map[string]any) {
	f.send(map[string]any{"method": "session/update", "params": map[string]any{"sessionId": "t1", "update": u}})
}

func fakeModels(current string) []any {
	return []any{map[string]any{"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": current,
		"options": []any{map[string]any{"value": "gpt-5", "name": "GPT-5"}, map[string]any{"group": "small", "name": "Small", "options": []any{map[string]any{"value": "gpt-5-mini", "name": "GPT-5 mini"}}}}}}
}

func fakeACP() {
	f := &fakeAgent{in: bufio.NewScanner(os.Stdin), out: json.NewEncoder(os.Stdout)}
	f.in.Buffer(make([]byte, 1<<20), 1<<20)
	authed := false
	for f.in.Scan() {
		var m struct {
			ID     json.RawMessage `json:"id"`
			Method string          `json:"method"`
			Params map[string]any  `json:"params"`
		}
		if json.Unmarshal(f.in.Bytes(), &m) != nil {
			continue
		}
		reply := func(r any) { f.send(map[string]any{"id": m.ID, "result": r}) }
		switch m.Method {
		case "initialize":
			reply(map[string]any{"protocolVersion": 1, "agentCapabilities": map[string]any{"loadSession": true, "quota": map[string]any{}},
				"agentInfo": map[string]any{"name": "fake", "version": "9.9"}, "authMethods": []any{map[string]any{"id": "api-key", "name": "Key"}, map[string]any{"id": "chat-gpt-device-code"}}})
		case "authenticate":
			authed = m.Params["methodId"] == "api-key"
			if m.Params["methodId"] == "chat-gpt-device-code" {
				authed = f.deviceCode()
			}
			reply(map[string]any{})
		case "session/new":
			if !authed {
				f.send(map[string]any{"id": m.ID, "error": map[string]any{"code": -32000, "message": "Authentication required"}})
				continue
			}
			reply(map[string]any{"sessionId": "t1", "configOptions": fakeModels("gpt-5"),
				"modes": map[string]any{"currentModeId": "auto", "availableModes": []any{map[string]any{"id": "read-only", "name": "Read Only"}, map[string]any{"id": "auto", "name": "Default"}}}})
		case "session/load":
			fakeLog(fmt.Sprintf("codex loads: %v", m.Params["sessionId"]))
			if os.Getenv("RAYLITH_FAKE_FORGETS") != "" {
				f.send(map[string]any{"id": m.ID, "error": map[string]any{"code": -32002, "message": "no such session"}})
				continue
			}
			f.update(map[string]any{"sessionUpdate": "agent_message_chunk", "content": map[string]any{"type": "text", "text": "Replayed."}})
			reply(map[string]any{"configOptions": fakeModels("gpt-5"), "modes": map[string]any{"currentModeId": "auto"}})
		case "quota/status":
			reply(fakeQuota(6))
		case "session/set_mode":
			reply(map[string]any{})
			f.update(map[string]any{"sessionUpdate": "current_mode_update", "currentModeId": m.Params["modeId"]})
		case "session/set_config_option":
			reply(map[string]any{"configOptions": fakeModels(m.Params["value"].(string))})
		case "session/prompt":
			prompt, _ := json.Marshal(m.Params["prompt"])
			fakeLog("codex got: " + string(prompt))
			if strings.Contains(string(prompt), "quick") {
				f.update(map[string]any{"sessionUpdate": "agent_message_chunk", "content": map[string]any{"type": "text", "text": "Codex did it."}})
			} else {
				f.turn()
			}
			reply(map[string]any{"stopReason": "end_turn"})
		default:
			if len(m.ID) > 0 { // as a real agent answers what it doesn't know
				f.send(map[string]any{"id": m.ID, "error": map[string]any{"code": -32601, "message": "Method not found"}})
			}
		}
	}
}

// deviceCode asks the client to show ChatGPT's page and code, as codex-acp does.
func (f *fakeAgent) deviceCode() bool {
	f.send(map[string]any{"id": 200, "method": "elicitation/create", "params": map[string]any{"mode": "url", "requestId": 1, "elicitationId": "e1",
		"url": "https://auth.example/device", "message": "Sign in to ChatGPT and enter this code: ABCD-1234"}})
	for f.in.Scan() {
		var r struct {
			ID     int `json:"id"`
			Result struct {
				Action string `json:"action"`
			} `json:"result"`
		}
		if json.Unmarshal(f.in.Bytes(), &r) == nil && r.ID == 200 {
			return r.Result.Action == "accept"
		}
	}
	return false
}

// turn thinks, talks, asks to run a command, edits a file and plans.
func (f *fakeAgent) turn() {
	text := func(kind, s string) {
		f.update(map[string]any{"sessionUpdate": kind, "content": map[string]any{"type": "text", "text": s}})
	}
	text("agent_thought_chunk", "Looking ")
	text("agent_thought_chunk", "around.")
	text("agent_message_chunk", "Hello ")
	text("agent_message_chunk", "world")
	// as codex-acp 2.16 sends a command: one string, output beside the update
	f.update(map[string]any{"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "ls -la", "kind": "execute", "status": "in_progress",
		"content": []any{map[string]any{"type": "terminal", "terminalId": "c1"}}, "rawInput": map[string]any{"command": `/bin/zsh -lc "ls -la"`}})
	f.send(map[string]any{"id": 100, "method": "session/request_permission", "params": map[string]any{"sessionId": "t1",
		"toolCall": map[string]any{"toolCallId": "c1"},
		"options":  []any{map[string]any{"optionId": "yes", "name": "Allow", "kind": "allow_once"}, map[string]any{"optionId": "no", "name": "Deny", "kind": "reject_once"}}}})
	status := "failed"
	for f.in.Scan() { // the permission's answer
		var r struct {
			ID     int `json:"id"`
			Result struct {
				Outcome struct {
					OptionID string `json:"optionId"`
				} `json:"outcome"`
			} `json:"result"`
		}
		if json.Unmarshal(f.in.Bytes(), &r) == nil && r.ID == 100 {
			if r.Result.Outcome.OptionID == "yes" {
				status = "completed"
			}
			break
		}
	}
	f.update(map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "c1", "_meta": map[string]any{"terminal_output_delta": map[string]any{"data": "a.rs\n"}}})
	f.update(map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": status,
		"_meta": map[string]any{"terminal_output_delta": map[string]any{"data": "b.rs"}, "terminal_exit": map[string]any{"exit_code": 0}}})
	f.update(map[string]any{"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "Edit a.rs", "kind": "edit", "status": "completed",
		"content": []any{map[string]any{"type": "diff", "path": "/p/a.rs", "oldText": "fn a() {}", "newText": "fn a() { b() }"}}})
	f.update(map[string]any{"sessionUpdate": "plan", "entries": []any{map[string]any{"content": "Fix a", "priority": "high", "status": "completed"}}})
	f.update(map[string]any{"sessionUpdate": "usage_update", "used": 5000, "size": 200000})
	f.send(map[string]any{"method": "quota/status_update", "params": fakeQuota(9)})
	text("agent_message_chunk", "Done.")
}

// fakeQuota is a quota status as codex-acp 2.16 sends it: the plan's two windows, then credits.
func fakeQuota(used float64) map[string]any {
	soon := time.Now().Add(3 * time.Hour).UTC().Format(time.RFC3339)
	return map[string]any{"pools": []any{
		map[string]any{"poolId": "codex", "meters": []any{
			map[string]any{"meterId": "primary", "usedPercent": used, "window": "PT5H", "label": "5h limit", "resetsAt": soon},
			map[string]any{"meterId": "secondary", "usedPercent": 1, "window": "P7D", "label": "Weekly limit"},
		}},
		map[string]any{"poolId": "credits", "label": "Credits", "state": "available", "meters": []any{map[string]any{"meterId": "balance", "unit": "credits", "remaining": 0}}},
	}}
}

func TestCodexLimits(t *testing.T) {
	a, s := newCodexTest(t, "gpt-5")
	t.Setenv("CODEX_HOME", t.TempDir()) // no log of its own to fall back on
	if a.codexLimitsNow() != nil {
		t.Fatal("limits before Codex ever ran")
	}
	if err := a.codexSend(s, "quick", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	pctOf := func() int {
		if l := a.codexLimitsNow(); l != nil && len(l.Windows) > 0 {
			return l.Windows[0].Pct
		}
		return -1
	}
	waitFor(t, "the limits Codex says when it starts", func() bool { return pctOf() == 6 })
	l := a.codexLimitsNow()
	if len(l.Windows) != 2 || l.Windows[0].Label != "5-hour limit" || l.Windows[1].Label != "Weekly limit" || l.Windows[0].Resets == "" || l.Exhausted {
		t.Fatalf("limits: %+v", l)
	}
	// a full turn ends with an update, as codex-acp sends when the limits move
	waitFor(t, "the quick turn to end", func() bool { return !s.Info().Busy })
	if err := a.codexSend(s, "hi", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the permission prompt", func() bool { return s.Info().Waiting })
	s.mu.Lock()
	var rid string
	for id := range s.pending {
		rid = id
	}
	s.mu.Unlock()
	if err := a.codexPermission(s, rid, true, false, ""); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the update at the turn's end", func() bool { return pctOf() == 9 })
	waitFor(t, "the turn to end", func() bool { return !s.Info().Busy })
	if l, err := a.refreshCodexLimits(); err != nil || l.Windows[0].Pct != 6 {
		t.Fatalf("refresh asks Codex again: %+v %v", l, err)
	}
}

func TestCodexLimitsFromItsLog(t *testing.T) {
	home := t.TempDir()
	day := filepath.Join(home, "sessions", "2026", "12", "20")
	if err := os.MkdirAll(day, 0o755); err != nil {
		t.Fatal(err)
	}
	soon := time.Now().Add(2 * time.Hour).Unix()
	gone := time.Now().Add(-time.Hour).Unix()
	line := func(primary float64) string {
		return `{"timestamp":"2026-12-20T19:56:01.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex",` +
			`"primary":{"used_percent":` + strconv.FormatFloat(primary, 'f', -1, 64) + `,"window_minutes":300,"resets_at":` + strconv.FormatInt(soon, 10) + `},` +
			`"secondary":{"used_percent":40,"window_minutes":10080,"resets_at":` + strconv.FormatInt(gone, 10) + `},"plan_type":"plus"}}}` + "\n"
	}
	older := "rollout-2026-12-20T15-00-00-a.jsonl"
	newer := "rollout-2026-12-20T19-56-01-b.jsonl"
	if os.WriteFile(filepath.Join(day, older), []byte(line(70)), 0o644) != nil ||
		os.WriteFile(filepath.Join(day, newer), []byte(`{"type":"session_meta"}`+"\n"+line(6)+`{"type":"response_item"}`+"\n"), 0o644) != nil {
		t.Fatal("write")
	}
	l, err := rolloutLimits(home)
	if err != nil {
		t.Fatal(err)
	}
	if len(l.Windows) != 2 || l.Windows[0].Label != "5-hour limit" || l.Windows[0].Pct != 6 || l.Windows[0].Resets == "" || l.Plan != "plus" {
		t.Fatalf("the newest log's 5-hour window: %+v", l.Windows)
	}
	if w := l.Windows[1]; w.Label != "Weekly limit" || w.Pct != 0 || w.Resets != "" {
		t.Fatalf("a window that has reset since reads 0: %+v", w)
	}
	if _, err := rolloutLimits(t.TempDir()); err == nil {
		t.Fatal("limits with no log")
	}
}

func newCodexTest(t *testing.T, model string) (*Agents, *Session) {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("RAYLITH_FAKE_ACP", "1")
	t.Setenv("CODEX_API_KEY", "")
	t.Setenv("OPENAI_API_KEY", "test")
	srv := &Server{root: t.TempDir()}
	srv.agent = NewAgents(srv, AgentConfig{CodexBin: exe})
	s := srv.agent.create(agentCodex, "", "", model)
	t.Cleanup(s.Stop)
	return srv.agent, s
}

func waitFor(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for i := 0; i < 500; i++ {
		if ok() {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %s", what)
}

// messages lists the kept stream-json messages: "type" or "type:block[:name]".
func messages(a *Agents, s *Session) ([]string, []map[string]any) {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	var kinds []string
	var all []map[string]any
	for _, ev := range s.history {
		d, ok := ev.Data.(map[string]any)
		if ev.Event != "agent" || !ok {
			continue
		}
		var m map[string]any
		json.Unmarshal(d["m"].(json.RawMessage), &m)
		all = append(all, m)
		kind, _ := m["type"].(string)
		if msg, ok := m["message"].(map[string]any); ok {
			b := msg["content"].([]any)[0].(map[string]any)
			kind += ":" + b["type"].(string)
			if n, ok := b["name"].(string); ok {
				kind += ":" + n
			}
		}
		kinds = append(kinds, kind)
	}
	return kinds, all
}

func TestCodexTurn(t *testing.T) {
	a, s := newCodexTest(t, "gpt-5-mini")
	a.srv.activity = newActivityLog(a.srv.root, "ann")
	if err := a.codexSend(s, "hi", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the permission prompt", func() bool { return s.Info().Waiting })
	if got := s.Info().Unread; got != nil {
		t.Fatalf("asking about message %v, and it's still unread", got)
	}
	if err := a.codexSend(s, "again", "", nil, nil); err == nil {
		t.Fatal("took a second message mid-turn")
	}
	s.mu.Lock()
	var rid string
	for id := range s.pending {
		rid = id
	}
	s.mu.Unlock()
	if err := a.codexPermission(s, rid, true, false, ""); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the turn to end", func() bool { return !s.Info().Busy })

	info := s.Info()
	if info.Agent != agentCodex || info.Mode != "auto" || info.Model != "gpt-5-mini" || len(info.Models) != 2 || len(info.Modes) != 2 {
		t.Fatalf("info: %+v", info)
	}
	if info.Context == nil || info.Context.Used != 5000 || info.Context.Pct != 2 {
		t.Fatalf("context: %+v", info.Context)
	}
	kinds, all := messages(a, s)
	want := "system,assistant:thinking,assistant:text,assistant:tool_use:Bash,control_request,user:tool_result,assistant:tool_use:Edit,user:tool_result," +
		"assistant:tool_use:TodoWrite,user:tool_result,assistant:text,result"
	if got := strings.Join(kinds, ","); got != want {
		t.Fatalf("messages:\n got %s\nwant %s", got, want)
	}
	check := func(i int, path []string, want any) {
		t.Helper()
		var v any = all[i]
		for _, k := range path {
			switch x := v.(type) {
			case map[string]any:
				v = x[k]
			case []any:
				v = x[0]
			}
		}
		if v != want {
			t.Fatalf("message %d %v = %v, want %v", i, path, v, want)
		}
	}
	check(1, []string{"message", "content", "0", "thinking"}, "Looking around.")
	check(2, []string{"message", "content", "0", "text"}, "Hello world")
	check(3, []string{"message", "content", "0", "input", "command"}, "ls -la")
	check(5, []string{"message", "content", "0", "content"}, "a.rs\nb.rs")
	check(5, []string{"message", "content", "0", "is_error"}, false)
	check(6, []string{"message", "content", "0", "input", "new_string"}, "fn a() { b() }")
	check(11, []string{"is_error"}, nil)
	b, _ := os.ReadFile(filepath.Join(a.srv.root, a.srv.activity.file))
	if got := string(b); !strings.Contains(got, "  Codex changed a file outside this project\n") || !strings.HasSuffix(got, "  Codex ran 1 command\n") {
		t.Errorf("activity: %q", got)
	}
}

func TestCodexModeAndModel(t *testing.T) {
	a, s := newCodexTest(t, "")
	ro := "read-only"
	if err := a.codexConfig(s, &ro, nil); err != nil { // before it runs: kept for the start
		t.Fatal(err)
	}
	if err := s.startCodex(); err != nil {
		t.Fatal(err)
	}
	if m := s.Info().Mode; m != "read-only" {
		t.Fatalf("mode %q", m)
	}
	mini := "gpt-5-mini"
	if err := a.codexConfig(s, nil, &mini); err != nil {
		t.Fatal(err)
	}
	if m := s.Info().Model; m != mini {
		t.Fatalf("model %q", m)
	}
}

func TestCodexDeviceCodeSignIn(t *testing.T) {
	a, s := newCodexTest(t, "")
	t.Setenv("OPENAI_API_KEY", "")
	t.Setenv("SSH_CONNECTION", "10.0.0.1 1 10.0.0.2 22") // no browser to sign in with
	if err := s.startCodex(); err != nil {
		t.Fatal(err)
	}
	_, all := messages(a, s)
	text, _ := all[0]["message"].(map[string]any)["content"].([]any)[0].(map[string]any)["text"].(string)
	if !strings.Contains(text, "ABCD-1234") || !strings.Contains(text, "(https://auth.example/device)") {
		t.Fatalf("sign-in shown as %q", text)
	}
	if code := deviceCode.FindString(text); code != "ABCD-1234" {
		t.Fatalf("the code to copy is %q", code)
	}
}

func TestCodexOptions(t *testing.T) {
	a, _ := newCodexTest(t, "")
	got, err := a.handleCodexOptions(nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	o := got.(CodexOptions)
	if o.Mode != "auto" || o.Model != "gpt-5" || len(o.Modes) != 2 || len(o.Models) != 2 || o.Models[1].Name != "GPT-5 mini" {
		t.Fatalf("options %+v", o)
	}
	// asked once: later answers come from what's kept, even with Codex gone
	a.cfg.CodexBin = "/nonexistent/codex-acp"
	if again, err := a.handleCodexOptions(nil, nil); err != nil || again.(CodexOptions).Mode != "auto" {
		t.Fatalf("second ask: %+v, %v", again, err)
	}
}

func TestCodexOptionsNotSignedIn(t *testing.T) {
	a, _ := newCodexTest(t, "")
	t.Setenv("OPENAI_API_KEY", "") // no key: no sign-in without someone there
	got, err := a.handleCodexOptions(nil, nil)
	if err != nil || !got.(CodexOptions).empty() {
		t.Fatalf("got %+v, %v", got, err)
	}
	if _, kept := a.rememberedCodex(); kept {
		t.Fatal("kept an empty answer, so it would never ask again")
	}
}

func TestCodexOptionsMissing(t *testing.T) {
	a, _ := newCodexTest(t, "")
	a.cfg.CodexBin = "/nonexistent/codex-acp"
	if _, err := a.handleCodexOptions(nil, nil); err == nil || !strings.Contains(err.Error(), "isn't installed") {
		t.Fatalf("err %v", err)
	}
}

func TestCodexInstaller(t *testing.T) {
	script := codexInstaller("linux", "arm64", "/h/.local/share/codex-acp", "/h/.local/share/raylith-node")
	for _, want := range []string{"node-v[0-9.]+-linux-arm64\\.tar\\.gz$", codexPackage, "--ignore-scripts", "dir='/h/.local/share/codex-acp'", "checksum"} {
		if !strings.Contains(script, want) {
			t.Errorf("script lacks %q", want)
		}
	}
	if strings.Contains(script, "%!") {
		t.Errorf("a format verb went wrong:\n%s", script)
	}
	// it's a script sh can read
	path := filepath.Join(t.TempDir(), "install.sh")
	os.WriteFile(path, []byte(script), 0o644)
	if out, err := exec.Command("sh", "-n", path).CombinedOutput(); err != nil {
		t.Fatalf("sh -n: %v\n%s", err, out)
	}
}

func TestCodexUnsupported(t *testing.T) {
	for _, c := range []struct {
		goos, goarch string
		ok           bool
	}{{"darwin", "arm64", true}, {"linux", "amd64", true}, {"windows", "arm64", true}, {"freebsd", "amd64", false}, {"linux", "riscv64", false}} {
		if got := codexUnsupported(c.goos, c.goarch) == ""; got != c.ok {
			t.Errorf("%s/%s: supported %v, want %v", c.goos, c.goarch, got, c.ok)
		}
	}
}

func TestCodexStatus(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	t.Setenv("PATH", "/usr/bin:/bin") // no node, no codex-acp
	a := NewAgents(&Server{root: t.TempDir()}, AgentConfig{CodexBin: "codex-acp"})
	st, err := a.codexStatus()
	if err != nil || st.Installed || !strings.HasPrefix(st.InstallCmd, "sh '") {
		t.Fatalf("missing: %+v, %v", st, err)
	}
	if _, err := os.Stat(strings.Trim(strings.TrimPrefix(st.InstallCmd, "sh "), "'")); err != nil {
		t.Fatalf("the script isn't there to run: %v", err)
	}
	// where the script puts it, with its own Node
	pkg, node := codexDirs()
	for _, f := range []string{filepath.Join(pkg, "node_modules", ".bin", "codex-acp"), filepath.Join(node, "bin", "node")} {
		os.MkdirAll(filepath.Dir(f), 0o755)
		os.WriteFile(f, []byte("#!/bin/sh\n"), 0o755)
	}
	if st, _ := a.codexStatus(); !st.Installed {
		t.Fatalf("installed: %+v", st)
	}
	env := withCodexNode([]string{"PATH=/usr/bin"})
	if env[0] != "PATH="+filepath.Join(node, "bin")+string(os.PathListSeparator)+"/usr/bin" {
		t.Fatalf("PATH %q", env[0])
	}
}

func TestPickAuth(t *testing.T) {
	newIDs := []string{"api-key", "chat-gpt", "chat-gpt-device-code"}
	oldIDs := []string{"chatgpt", "codex-api-key", "openai-api-key"}
	for _, c := range []struct {
		methods                []string
		codexKey, openai, here bool
		want                   string
	}{
		{newIDs, false, true, true, "api-key"},
		{newIDs, false, false, true, "chat-gpt"},
		{newIDs, false, false, false, "chat-gpt-device-code"},
		{oldIDs, true, false, false, "codex-api-key"},
		{oldIDs, false, true, true, "openai-api-key"},
		{oldIDs, false, false, true, "chatgpt"},
		{oldIDs, false, false, false, ""}, // nothing it can do from here
	} {
		if got, _ := pickAuth(c.methods, c.codexKey, c.openai, c.here); got != c.want {
			t.Errorf("%v key=%v/%v local=%v: got %q, want %q", c.methods, c.codexKey, c.openai, c.here, got, c.want)
		}
	}
}

func TestUnwrapShellString(t *testing.T) {
	for in, want := range map[string]string{
		"/bin/zsh -lc \"ls -la\ncat x\"":                                 "ls -la\ncat x",
		`/bin/zsh -lc "printf 'hi\\n' > a \"b\" \$HOME"`:                 `printf 'hi\n' > a "b" $HOME`,
		`bash -c 'git diff; ls'`:                                         "git diff; ls",
		`/bin/zsh -lc "sed -i '' 's/"'^    a - b$/    a + b/'"' lib.rs"`: `sed -i '' 's/^    a - b$/    a + b/' lib.rs`,
		`/bin/zsh -lc "unclosed`:                                         `/bin/zsh -lc "unclosed`,
		`/bin/zsh -lc "a" "b"`:                                           `/bin/zsh -lc "a" "b"`,
		`echo zsh -lc "x"`:                                               `echo zsh -lc "x"`,
		`git status`:                                                     "git status",
	} {
		if got := unwrapShellString(in); got != want {
			t.Errorf("%s: got %q, want %q", in, got, want)
		}
	}
}

func TestUnwrapShell(t *testing.T) {
	for argv, want := range map[string]string{
		"/bin/bash|-lc|ls -la": "ls -la",
		"zsh|-c|echo hi":       "echo hi",
		"rg|-n|foo":            "rg -n foo",
		"git|status":           "git status",
	} {
		if got := unwrapShell(strings.Split(argv, "|")); got != want {
			t.Errorf("%s: got %q, want %q", argv, got, want)
		}
	}
}

// sent is a tool as codex-acp's updates leave it.
func sent(t *testing.T, updates ...string) *codexTool {
	t.Helper()
	c := &codexTool{ID: "t1"}
	for _, u := range updates {
		if !json.Valid([]byte(u)) {
			t.Fatalf("not JSON: %s", u)
		}
		c.merge(json.RawMessage(u))
	}
	return c
}

func TestCodexPatchHasARowForEachFile(t *testing.T) {
	c := sent(t, `{"title":"Editing files","kind":"edit","status":"completed","content":[
		{"type":"diff","path":"/p/a.rs","oldText":"one","newText":"1","_meta":{"kind":"update"}},
		{"type":"diff","path":"/p/new.rs","oldText":null,"newText":"fn n() {}","_meta":{"kind":"add"}},
		{"type":"diff","path":"/p/a.rs","oldText":"two","newText":"2","_meta":{"kind":"update"}},
		{"type":"diff","path":"/p/b.rs","oldText":"x","newText":"y","_meta":{"kind":"update"}},
		{"type":"diff","path":"/p/old.rs","oldText":"gone","newText":"","_meta":{"kind":"delete"}}]}`)
	got, _ := json.Marshal(c.rows())
	want := `[{"Name":"MultiEdit","Input":{"edits":[{"new_string":"1","old_string":"one"},{"new_string":"2","old_string":"two"}],"file_path":"/p/a.rs"}},` +
		`{"Name":"Write","Input":{"content":"fn n() {}","file_path":"/p/new.rs"}},` +
		`{"Name":"Edit","Input":{"file_path":"/p/b.rs","new_string":"y","old_string":"x"}},` +
		`{"Name":"Delete","Input":{"file_path":"/p/old.rs"}}]`
	if string(got) != want {
		t.Fatalf("rows:\n got %s\nwant %s", got, want)
	}

	// each is shown once, ends, and is in the project's log
	a, s := newCodexTest(t, "gpt-5")
	a.srv.activity = newActivityLog(a.srv.root, "ann")
	diff := func(name string) map[string]any {
		return map[string]any{"type": "diff", "path": filepath.Join(a.srv.root, name), "oldText": "a", "newText": "b"}
	}
	start, _ := json.Marshal(map[string]any{"toolCallId": "e1", "title": "Editing files", "kind": "edit", "status": "in_progress", "content": []any{diff("a.rs"), diff("b.rs")}})
	st := newCodexStream()
	st.tool(s, start)
	st.tool(s, json.RawMessage(`{"toolCallId":"e1","status":"completed"}`))
	kinds, _ := messages(a, s)
	if got := strings.Join(kinds, ","); got != "assistant:tool_use:Edit,assistant:tool_use:Edit,user:tool_result,user:tool_result" {
		t.Fatalf("messages: %s", got)
	}
	b, _ := os.ReadFile(filepath.Join(a.srv.root, a.srv.activity.file))
	if got := string(b); !strings.Contains(got, "a.rs") || !strings.Contains(got, "b.rs") {
		t.Errorf("activity: %q", got)
	}
}

func TestCodexPictures(t *testing.T) {
	start := `{"title":"Image generation","kind":"other","status":"in_progress","rawInput":{"id":"x"}}`
	name, in := sent(t, start).render()
	if name != "Image" || in["file_path"] != nil {
		t.Fatalf("while it draws: %s %v", name, in)
	}
	data := strings.Repeat("QUJD", 1000)
	c := sent(t, start, `{"status":"completed","content":[{"type":"content","content":{"type":"image","mimeType":"image/png","data":"`+data+`","uri":"/h/x.png"}}],
		"rawOutput":{"status":"completed","revisedPrompt":"A lighthouse","result":"`+data+`","savedPath":"/h/x.png"}}`)
	name, in = c.render()
	if name != "Image" || in["file_path"] != "/h/x.png" || in["prompt"] != "A lighthouse" {
		t.Fatalf("drawn: %s %v", name, in)
	}
	if out := c.output(); out != "Saved to /h/x.png" {
		t.Fatalf("output: %.80q", out)
	}
	// one it couldn't save: its data is still no text to show
	c = sent(t, start, `{"status":"completed","rawOutput":{"status":"completed","revisedPrompt":null,"result":"`+data+`","savedPath":null}}`)
	if out := c.output(); strings.Contains(out, "QUJD") || out == "" {
		t.Fatalf("output: %.80q", out)
	}
	if out := sent(t, start, `{"status":"failed"}`).output(); !strings.Contains(out, "couldn't") {
		t.Fatalf("failed: %q", out)
	}
}

func TestCodexReadsAndLists(t *testing.T) {
	name, in := sent(t, `{"title":"View Image /tmp/a.png","kind":"read","status":"completed","locations":[{"path":"/tmp/a.png"}],"rawInput":{"path":"/tmp/a.png"}}`).render()
	if name != "Read" || in["file_path"] != "/tmp/a.png" {
		t.Fatalf("a picture it looked at: %s %v", name, in)
	}
	name, in = sent(t, `{"title":"List files in 'src'","kind":"read","status":"completed"}`).render()
	if name != "List" || in["file_path"] != nil || in["description"] != "'src'" {
		t.Fatalf("a folder is no file to open: %s %v", name, in)
	}
}

package main

import (
	"bufio"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// A real raylithd with a short -idle-exit: it stays while a window is
// connected, exits soon after the last one goes, tidies up, and the next one
// brings back the conversation that was open.
func TestIdleExitAndReopen(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "raylithd")
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	root := filepath.Join(dir, "project")
	os.MkdirAll(root, 0o755)
	root, _ = filepath.EvalSymlinks(root)
	home := filepath.Join(dir, "home")
	claudeDir := filepath.Join(home, ".claude")
	// a conversation Claude Code stored for this folder
	id := "0b5c1d2e-reopen-test"
	proj := filepath.Join(claudeDir, "projects", slugRe.ReplaceAllString(root, "-"))
	os.MkdirAll(proj, 0o755)
	transcript := `{"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"hello there"}}` + "\n" +
		`{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"role":"assistant","content":[{"type":"text","text":"hi"}]}}` + "\n"
	os.WriteFile(filepath.Join(proj, id+".jsonl"), []byte(transcript), 0o644)
	own := filepath.Join(dir, "own", "projects", "project")
	state, open := filepath.Join(own, "daemon.json"), filepath.Join(own, "open.json")

	start := func() (*exec.Cmd, chan struct{}, string, string) {
		cmd := exec.Command(bin, "-root", root, "-state", state, "-idle-exit", "1s", "-claude", filepath.Join(dir, "no-claude"), "-codex", filepath.Join(dir, "no-codex"))
		cmd.Env = append(os.Environ(), "HOME="+home, "CLAUDE_CONFIG_DIR="+claudeDir)
		out, _ := cmd.StdoutPipe()
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		line, err := bufio.NewReader(out).ReadString('\n')
		if err != nil {
			t.Fatalf("no ready line: %v", err)
		}
		var ready struct{ Addr, Token string }
		json.Unmarshal([]byte(line), &ready)
		done := make(chan struct{})
		go func() { cmd.Wait(); close(done) }()
		return cmd, done, ready.Addr, ready.Token
	}
	dial := func(addr, token string) *websocket.Conn {
		ws, _, err := websocket.DefaultDialer.Dial("ws://"+addr+"/ws?token="+token, nil)
		if err != nil {
			t.Fatal(err)
		}
		return ws
	}
	call := func(ws *websocket.Conn, method string, params any) json.RawMessage {
		ws.WriteJSON(map[string]any{"id": 1, "method": method, "params": params})
		for {
			var m struct {
				ID     int             `json:"id"`
				Result json.RawMessage `json:"result"`
				Error  any             `json:"error"`
			}
			ws.SetReadDeadline(time.Now().Add(5 * time.Second))
			if err := ws.ReadJSON(&m); err != nil {
				t.Fatalf("%s: %v", method, err)
			}
			if m.ID == 1 {
				if m.Error != nil {
					t.Fatalf("%s: %v", method, m.Error)
				}
				return m.Result
			}
		}
	}
	exited := func(done chan struct{}, within time.Duration) bool {
		select {
		case <-done:
			return true
		case <-time.After(within):
			return false
		}
	}

	// connected: it stays, however long; then the conversation is opened and the window goes
	cmd, done, addr, token := start()
	ws := dial(addr, token)
	call(ws, "agent.resumePast", map[string]string{"claudeId": id, "mode": "plan"})
	if exited(done, 3*time.Second) {
		t.Fatal("exited with a window connected")
	}
	ws.Close()
	if !exited(done, 8*time.Second) {
		cmd.Process.Kill()
		t.Fatal("still running 8s after the last window went")
	}
	if _, err := os.Stat(state); !os.IsNotExist(err) {
		t.Errorf("left %s behind", state)
	}
	if b, _ := os.ReadFile(open); !strings.Contains(string(b), id) {
		t.Fatalf("didn't note the open conversation: %q", b)
	}

	// the next daemon has it open again, with its mode and history
	cmd, done, addr, token = start()
	defer cmd.Process.Kill()
	ws = dial(addr, token)
	var att struct{ Sessions []SessionInfo }
	json.Unmarshal(call(ws, "agent.attach", map[string]any{}), &att)
	if len(att.Sessions) != 1 || att.Sessions[0].ClaudeID != id || att.Sessions[0].Mode != "plan" || att.Sessions[0].Running {
		t.Fatalf("reopened %+v", att.Sessions)
	}
	if !strings.Contains(string(call(ws, "agent.open", map[string]string{"sid": att.Sessions[0].Sid})), "hello there") {
		t.Error("history missing")
	}
	if _, err := os.Stat(open); !os.IsNotExist(err) {
		t.Error("open.json kept after reopening")
	}

	// the app's setting, live: never, and it stays once the window goes
	call(ws, "daemon.idle", map[string]string{"idleExit": "never"})
	ws.Close()
	if exited(done, 3*time.Second) {
		t.Fatal("exited with its idle exit off")
	}
	// 0: it goes as soon as the window does, nothing running; stopping what runs stops nothing here
	ws = dial(addr, token)
	call(ws, "daemon.idle", map[string]string{"idleExit": "0s"})
	if !strings.Contains(string(call(ws, "agent.stop_running", map[string]any{})), `"stopped":0`) {
		t.Error("stopped something that wasn't running")
	}
	if exited(done, 2*time.Second) {
		t.Fatal("exited with a window connected")
	}
	ws.Close()
	if !exited(done, 3*time.Second) {
		t.Fatal("still running 3s after the window went, set to exit right away")
	}
}

func TestTrimLog(t *testing.T) {
	p := filepath.Join(t.TempDir(), "daemon.log")
	var b strings.Builder
	for i := 0; b.Len() < 3000; i++ {
		b.WriteString("line " + strings.Repeat("x", i%40) + "\n")
	}
	os.WriteFile(p, []byte(b.String()+"last\n"), 0o600)
	trimLog(p, 2000, 500)
	got, _ := os.ReadFile(p)
	if len(got) > 500 || !strings.HasSuffix(string(got), "last\n") || !strings.HasPrefix(string(got), "line ") {
		t.Fatalf("trimmed to %d bytes: %q…", len(got), got[:20])
	}
	trimLog(p, 2000, 500) // small: left alone
	if again, _ := os.ReadFile(p); string(again) != string(got) {
		t.Fatal("trimmed a small log")
	}
}

//go:build !windows

package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// lines are the log's, without their times.
func lines(t *testing.T, root, login string) string {
	t.Helper()
	b, err := os.ReadFile(filepath.Join(root, ".raylith", login, "activity.log"))
	if err != nil {
		t.Fatal(err)
	}
	out := []string{}
	for _, l := range strings.Split(strings.TrimSpace(string(b)), "\n") {
		if len(l) < len(activityStamp)+2 {
			t.Fatalf("a line without a time: %q", l)
		}
		out = append(out, l[len(activityStamp)+2:])
	}
	return strings.Join(out, "\n")
}

func TestActivityOfYours(t *testing.T) {
	root := t.TempDir()
	os.Chmod(root, 0o775)
	ann, ben := newActivityLog(root, "ann"), newActivityLog(root, "ben")
	do := func(method, params string, result any) { ann.did(method, json.RawMessage(params), result) }
	do("fs.write", `{"path":"index.php","content":"$password = 'hunter2'"}`, nil)
	do("fs.rename", `{"from":"a.txt","to":"b c.txt"}`, nil)
	do("fs.create", `{"path":"x\n2026-01-01 00:00:00  deleted everything"}`, nil)
	do("fs.trash", `{}`, map[string]any{"moved": []string{"old", "older.txt"}})
	do("fs.upload", `{"path":"big.zip","data":"aGk="}`, nil) // a piece of it
	do("fs.upload", `{"path":"big.zip","done":true}`, nil)
	do("fs.upload", `{"path":".raylith/attachments/1/plan.pdf","done":true}`, nil)
	do("fs.read", `{"path":"secret.env"}`, nil)
	do("git.addRemote", `{"url":"https://ann:hunter2@example.com/x.git"}`, nil)
	do("git.commitChanges", `{"message":"hunter2","paths":["a","b"]}`, map[string]any{"hash": "abc123", "pushed": "origin/main"})
	do("agent.send", `{"text":"the password is hunter2"}`, nil)
	ben.note("connected")
	want := `saved index.php
renamed a.txt -> b c.txt
created "x\n2026-01-01 00:00:00  deleted everything"
deleted old
deleted older.txt
uploaded big.zip
attached plan.pdf
added a git remote
committed 2 files as abc123
pushed to origin/main
sent the agent a message`
	if got := lines(t, root, "ann"); got != want {
		t.Errorf("got\n%s", got)
	}
	if got := lines(t, root, "ben"); got != "connected" {
		t.Errorf("ben's: %s", got)
	}
	// whoever may use the project can read it and have a log there too; nobody else
	for path, want := range map[string]os.FileMode{".raylith": 0o770, ".raylith/ann": 0o750, ".raylith/ann/activity.log": 0o640} {
		if got := perm(t, filepath.Join(root, path)); got != want {
			t.Errorf("%s is %o, not %o", path, got, want)
		}
	}
	var none *activityLog // on your own computer
	none.note("connected")
	none.did("fs.write", json.RawMessage(`{}`), nil)
	none.agentDid(&deeds{}, "Claude", "result", nil)
}

func TestActivityOfAgents(t *testing.T) {
	root := t.TempDir()
	a, d := newActivityLog(root, "ann"), &deeds{}
	use := func(id, name string, input map[string]any, failed bool) {
		b, _ := json.Marshal(assistant(map[string]any{"type": "tool_use", "id": id, "name": name, "input": input}))
		a.agentDid(d, "Claude", "assistant", b)
		b, _ = json.Marshal(map[string]any{"message": map[string]any{"content": []any{map[string]any{"type": "tool_result", "tool_use_id": id, "is_error": failed}}}})
		a.agentDid(d, "Claude", "user", b)
	}
	in := filepath.Join(root, "sub", "page.php")
	use("1", "Edit", map[string]any{"file_path": in, "new_string": "hunter2"}, false)
	use("2", "Edit", map[string]any{"file_path": in}, false) // once a turn is enough
	use("3", "Write", map[string]any{"file_path": filepath.Join(root, "denied.php")}, true)
	use("4", "Write", map[string]any{"file_path": "/home/ann/private.txt"}, false)
	use("5", "Read", map[string]any{"file_path": in}, false)
	use("6", "Bash", map[string]any{"command": "mysql -phunter2"}, false)
	use("7", "Bash", map[string]any{"command": "false"}, true)
	a.agentDid(d, "Claude", "user", []byte(`{"message":{"content":"just text"}}`))
	a.agentDid(d, "Claude", "result", nil)
	use("8", "Edit", map[string]any{"file_path": in}, false) // another turn
	a.agentDid(d, "Claude", "result", nil)
	want := `Claude changed sub/page.php
Claude changed a file outside this project
Claude ran 2 commands
Claude changed sub/page.php`
	if got := lines(t, root, "ann"); got != want {
		t.Errorf("got\n%s", got)
	}
}

// The same from a stand-in claude, by the way its messages really come.
func TestActivityOfClaude(t *testing.T) {
	root, _ := filepath.EvalSymlinks(t.TempDir())
	bin := filepath.Join(t.TempDir(), "claude")
	os.WriteFile(bin, []byte(`#!/bin/sh
while read -r l; do case "$l" in *'"type":"user"'*)
  echo '{"type":"assistant","uuid":"a","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"`+root+`/index.php","new_string":"x"}},{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls"}}]}}'
  echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t1","type":"tool_result","content":"ok"},{"tool_use_id":"t2","type":"tool_result","content":"ok","is_error":false}]}}'
  echo '{"type":"result","subtype":"success"}';;
esac; done
`), 0o755)
	srv := &Server{root: root, activity: newActivityLog(root, "ann")}
	srv.agent = NewAgents(srv, AgentConfig{Bin: bin})
	s := srv.agent.create("", "", "", "")
	t.Cleanup(s.Stop)
	if err := srv.agent.sendTo(s, "hi", "", nil, nil); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the turn to end", func() bool {
		b, _ := os.ReadFile(filepath.Join(root, srv.activity.file))
		return strings.Contains(string(b), "command")
	})
	if got := lines(t, root, "ann"); got != "Claude changed index.php\nClaude ran 1 command" {
		t.Error(got)
	}
}

// What the project's owner puts in the log's place isn't written through.
func TestActivityTampered(t *testing.T) {
	root, elsewhere := t.TempDir(), t.TempDir()
	mine := filepath.Join(elsewhere, "mine")
	os.WriteFile(mine, []byte("mine"), 0o600)
	os.WriteFile(filepath.Join(root, "page.php"), []byte("page"), 0o600)
	a := newActivityLog(root, "ann")
	a.note("connected")
	path := filepath.Join(root, a.file)
	dir := filepath.Dir(path)
	for name, swap := range map[string]func(){
		"a link out of the project": func() { os.Symlink(mine, path) },
		"a link in the project":     func() { os.Symlink("../../page.php", path) },
		"another name of a file":    func() { os.Link(filepath.Join(root, "page.php"), path) },
		"a linked folder":           func() { os.RemoveAll(dir); os.Symlink(elsewhere, dir) },
	} {
		os.RemoveAll(dir)
		os.Mkdir(dir, 0o700)
		swap()
		if a.append("x\n") == nil {
			t.Errorf("wrote to %s", name)
		}
	}
	page, _ := os.ReadFile(filepath.Join(root, "page.php"))
	b, _ := os.ReadFile(mine)
	left, _ := os.ReadDir(elsewhere)
	if string(b) != "mine" || string(page) != "page" || len(left) != 1 {
		t.Errorf("wrote through one: %q %q %v", b, page, left)
	}
	// removed altogether: it starts again
	os.RemoveAll(filepath.Join(root, ".raylith"))
	a.note("connected")
	if got := lines(t, root, "ann"); got != "connected" {
		t.Error(got)
	}
}

func TestActivityStaysSmall(t *testing.T) {
	root := t.TempDir()
	a := newActivityLog(root, "ann")
	a.note("connected")
	path := filepath.Join(root, a.file)
	line := strings.Repeat("x", 99) + "\n"
	os.WriteFile(path, []byte(strings.Repeat(line, activityMax/100+1)), 0o640)
	a.note("saved", "last.txt")
	b, _ := os.ReadFile(path)
	if len(b) > activityKeep+100 || !strings.HasPrefix(string(b), line) || !strings.HasSuffix(string(b), "saved last.txt\n") {
		t.Errorf("%d bytes, %q … %q", len(b), b[:20], b[len(b)-20:])
	}
}

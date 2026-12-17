package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"log"
	"os"
	"os/exec"
	"strings"
	"sync"
	"time"
)

// Agent drives the official `claude` CLI in headless stream-json mode. Because
// it is Claude Code itself, it uses whatever login that CLI has (your Pro/Max
// subscription), plus all of Claude Code's tools, settings, MCP servers and
// sessions. Raylith never touches credentials.
//
// stdout lines are forwarded to clients untouched as "agent" events.
// Permission prompts arrive as control_request/can_use_tool and are answered
// by the UI through agent.permission.

type AgentConfig struct {
	Bin         string
	Mode        string
	Model       string
	AllowAPIKey bool
}

type Agent struct {
	srv *Server
	cfg AgentConfig

	mu        sync.Mutex
	cmd       *exec.Cmd
	stdin     io.WriteCloser
	sessionID string
	busy      bool
	pending   map[string]json.RawMessage // permission request id -> tool input
	stderr    *tailBuffer

	// The conversation so far, replayed to clients that attach later (the
	// daemon keeps running after the app disconnects). hmu also orders every
	// agent event against those snapshots. Lock order: hmu, then mu; so never
	// call emit while holding mu.
	hmu       sync.Mutex
	history   []event
	truncated bool
}

const maxHistory = 20000 // events; partial-text deltas are not kept

// emit sends an agent event to attached clients, keeping it for replay if keep.
func (a *Agent) emit(name string, data any, keep bool) {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	ev := event{Event: name, Data: data}
	if keep {
		if len(a.history) >= maxHistory {
			a.history = append(a.history[:0], a.history[len(a.history)/10:]...)
			a.truncated = true
		}
		a.history = append(a.history, ev)
	}
	a.srv.broadcastAttached(ev)
}

// attach subscribes c to agent events and sends the reply to request id: the
// status and the conversation so far, atomically with respect to new events.
func (a *Agent) attach(c *Conn, id int64) {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	history := make([]event, len(a.history))
	copy(history, a.history)
	a.srv.mu.Lock()
	c.attached = true
	a.srv.mu.Unlock()
	c.send(response{ID: id, Result: map[string]any{
		"status":    a.Status(),
		"history":   history,
		"truncated": a.truncated,
	}})
}

func NewAgent(s *Server, cfg AgentConfig) *Agent {
	return &Agent{srv: s, cfg: cfg, pending: map[string]json.RawMessage{}}
}

func registerAgent(s *Server) {
	a := s.agent
	s.handlers["agent.send"] = a.handleSend
	s.handlers["agent.permission"] = a.handlePermission
	s.handlers["agent.interrupt"] = a.handleInterrupt
	s.handlers["agent.resume"] = a.handleResume
	s.handlers["agent.new"] = a.handleNew
}

type AgentStatus struct {
	Running   bool   `json:"running"` // a claude process is alive
	Busy      bool   `json:"busy"`    // a turn is in progress
	SessionID string `json:"sessionId"`
}

func (a *Agent) Status() AgentStatus {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.statusLocked()
}

func (a *Agent) statusLocked() AgentStatus {
	return AgentStatus{Running: a.cmd != nil, Busy: a.busy, SessionID: a.sessionID}
}

func (a *Agent) broadcastStatus() {
	a.emit("agent.status", a.Status(), false)
	a.srv.writeState() // records busy, so the app won't replace a daemon mid-turn
}

// childEnv strips API credentials so claude falls back to its own login
// (your subscription) instead of silently billing an API key.
func (a *Agent) childEnv() []string {
	env := []string{}
	for _, kv := range os.Environ() {
		k := strings.ToUpper(strings.SplitN(kv, "=", 2)[0])
		if !a.cfg.AllowAPIKey && (k == "ANTHROPIC_API_KEY" || k == "ANTHROPIC_AUTH_TOKEN") {
			continue
		}
		if k == "CLAUDECODE" { // don't look like a nested session if raylithd was started from one
			continue
		}
		env = append(env, kv)
	}
	return env
}

// startLocked launches claude. Caller holds a.mu.
func (a *Agent) startLocked() error {
	bin, err := findClaude(a.cfg.Bin)
	if err != nil {
		return errors.New("claude CLI not found on this host: install Claude Code and run `claude` once to log in")
	}
	args := []string{
		"-p",
		"--input-format", "stream-json",
		"--output-format", "stream-json",
		"--verbose",
		"--include-partial-messages",
		"--permission-prompt-tool", "stdio",
		"--permission-mode", a.cfg.Mode,
	}
	if a.cfg.Model != "" {
		args = append(args, "--model", a.cfg.Model)
	}
	if a.sessionID != "" {
		args = append(args, "--resume", a.sessionID)
	}
	cmd := exec.Command(bin, args...)
	cmd.Dir = a.srv.root
	cmd.Env = a.childEnv()
	hideWindow(cmd)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	a.stderr = &tailBuffer{max: 8 << 10}
	cmd.Stderr = a.stderr
	if err := cmd.Start(); err != nil {
		return err
	}
	a.cmd, a.stdin = cmd, stdin
	log.Printf("claude started (pid %d, resume=%q)", cmd.Process.Pid, a.sessionID)
	go a.readLoop(cmd, stdout, a.stderr)
	return nil
}

func (a *Agent) readLoop(cmd *exec.Cmd, stdout io.Reader, stderr *tailBuffer) {
	r := bufio.NewReaderSize(stdout, 1<<20)
	for {
		line, err := r.ReadBytes('\n')
		if len(bytes.TrimSpace(line)) > 0 {
			a.onLine(bytes.TrimSpace(line))
		}
		if err != nil {
			break
		}
	}
	err := cmd.Wait()
	a.mu.Lock()
	if a.cmd == cmd {
		a.cmd, a.stdin, a.busy = nil, nil, false
		a.pending = map[string]json.RawMessage{}
	}
	a.mu.Unlock()
	msg := ""
	if err != nil {
		msg = err.Error()
	}
	log.Printf("claude exited: %v", err)
	a.emit("agent.exit", map[string]any{"error": msg, "stderr": stderr.String()}, true)
	a.broadcastStatus()
}

func (a *Agent) onLine(line []byte) {
	var head struct {
		Type      string          `json:"type"`
		Subtype   string          `json:"subtype"`
		SessionID string          `json:"session_id"`
		RequestID string          `json:"request_id"`
		Request   json.RawMessage `json:"request"`
	}
	if err := json.Unmarshal(line, &head); err != nil {
		log.Printf("claude: non-JSON output: %.200s", line)
		return
	}
	statusChanged := false
	a.mu.Lock()
	if head.SessionID != "" && head.SessionID != a.sessionID {
		a.sessionID = head.SessionID
		statusChanged = true
	}
	switch head.Type {
	case "result":
		a.busy = false
		statusChanged = true
	case "control_request":
		var req struct {
			Subtype string          `json:"subtype"`
			Input   json.RawMessage `json:"input"`
		}
		json.Unmarshal(head.Request, &req)
		if req.Subtype == "can_use_tool" {
			a.pending[head.RequestID] = req.Input
		}
	}
	a.mu.Unlock()

	// Partial text deltas are only for live typing; the final message replaces them.
	a.emit("agent", json.RawMessage(line), head.Type != "stream_event")
	if statusChanged {
		a.broadcastStatus()
	}
}

func (a *Agent) writeLocked(v any) error {
	if a.stdin == nil {
		return errors.New("agent not running")
	}
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	_, err = a.stdin.Write(append(b, '\n'))
	return err
}

func (a *Agent) handleSend(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Text string }](raw)
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(p.Text) == "" {
		return nil, errors.New("empty message")
	}
	a.mu.Lock()
	if a.cmd == nil {
		if err := a.startLocked(); err != nil {
			a.mu.Unlock()
			return nil, err
		}
	}
	a.mu.Unlock()
	// Every client (and a later reconnect) shows the message, not just the sender.
	a.emit("agent.user", map[string]any{"text": p.Text}, true)
	a.mu.Lock()
	err = a.writeLocked(map[string]any{
		"type":    "user",
		"message": map[string]any{"role": "user", "content": p.Text},
	})
	if err == nil {
		a.busy = true
	}
	a.mu.Unlock()
	a.broadcastStatus()
	return nil, err
}

func (a *Agent) handlePermission(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		RequestID string `json:"requestId"`
		Allow     bool   `json:"allow"`
		Message   string `json:"message"`
	}](raw)
	if err != nil {
		return nil, err
	}
	a.mu.Lock()
	input, ok := a.pending[p.RequestID]
	if !ok {
		a.mu.Unlock()
		return nil, errors.New("that permission request is no longer pending")
	}
	delete(a.pending, p.RequestID)
	var decision map[string]any
	if p.Allow {
		decision = map[string]any{"behavior": "allow", "updatedInput": input}
	} else {
		msg := p.Message
		if msg == "" {
			msg = "The user denied this action."
		}
		decision = map[string]any{"behavior": "deny", "message": msg}
	}
	err = a.writeLocked(map[string]any{
		"type": "control_response",
		"response": map[string]any{
			"subtype":    "success",
			"request_id": p.RequestID,
			"response":   decision,
		},
	})
	a.mu.Unlock()
	if err == nil {
		// let every client clear its prompt card
		a.emit("agent.permission.resolved", map[string]any{"requestId": p.RequestID, "allow": p.Allow}, true)
	}
	return nil, err
}

// handleInterrupt asks claude to stop the current turn; if it doesn't within a
// few seconds the process is killed (the session stays resumable).
func (a *Agent) handleInterrupt(c *Conn, _ json.RawMessage) (any, error) {
	a.mu.Lock()
	cmd := a.cmd
	err := a.writeLocked(map[string]any{
		"type":       "control_request",
		"request_id": randID(),
		"request":    map[string]any{"subtype": "interrupt"},
	})
	a.mu.Unlock()
	if cmd == nil {
		return nil, nil
	}
	go func() {
		time.Sleep(5 * time.Second)
		a.mu.Lock()
		stuck := a.cmd == cmd && a.busy
		a.mu.Unlock()
		if stuck {
			log.Print("interrupt ignored, killing claude")
			cmd.Process.Kill()
		}
	}()
	return nil, err
}

// handleResume picks the session the next claude process resumes. It only
// applies when no process is running (otherwise that session is kept).
func (a *Agent) handleResume(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		SessionID string `json:"sessionId"`
	}](raw)
	if err != nil {
		return nil, err
	}
	a.mu.Lock()
	if a.cmd == nil {
		a.sessionID = p.SessionID
	}
	st := a.statusLocked()
	a.mu.Unlock()
	a.broadcastStatus()
	return st, nil
}

// handleNew ends the current claude process and starts fresh next message.
func (a *Agent) handleNew(c *Conn, _ json.RawMessage) (any, error) {
	a.Stop()
	a.mu.Lock()
	a.sessionID = ""
	a.mu.Unlock()
	a.hmu.Lock()
	a.history, a.truncated = nil, false
	a.hmu.Unlock()
	a.emit("agent.reset", nil, false) // other clients clear their conversation too
	a.broadcastStatus()
	return nil, nil
}

func (a *Agent) Stop() {
	a.mu.Lock()
	cmd := a.cmd
	if a.stdin != nil {
		a.stdin.Close()
	}
	a.cmd, a.stdin, a.busy = nil, nil, false
	a.mu.Unlock()
	if cmd != nil && cmd.Process != nil {
		cmd.Process.Kill()
	}
}

func randID() string {
	b := make([]byte, 8)
	rand.Read(b)
	return hex.EncodeToString(b)
}

// tailBuffer keeps the last max bytes written (claude's stderr, for errors).
type tailBuffer struct {
	mu  sync.Mutex
	buf []byte
	max int
}

func (t *tailBuffer) Write(p []byte) (int, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.buf = append(t.buf, p...)
	if len(t.buf) > t.max {
		t.buf = t.buf[len(t.buf)-t.max:]
	}
	return len(p), nil
}

func (t *tailBuffer) String() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	return string(t.buf)
}

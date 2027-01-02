package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"os/exec"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// Agents drives the official `claude` CLI in headless stream-json mode, one
// process per conversation ("session"), several at once. Because it is Claude
// Code itself, it uses whatever login that CLI has (your Pro/Max subscription),
// plus all of Claude Code's tools, settings, MCP servers and sessions. Raylith
// never touches credentials.
//
// Events carry the session id ("sid"). Conversation events ("agent",
// "agent.user", ...) go to the connections viewing that session (agent.open,
// which first returns the conversation so far); session status goes to every
// attached connection, so the UI can show what each session is doing.
//
// Permission prompts arrive as control_request/can_use_tool and are answered
// by the UI through agent.permission. Raylith's own control requests (mode,
// model, context usage, rewind) get their control_response routed back here.

type AgentConfig struct {
	Bin         string
	CodexBin    string // codex-acp, for Codex conversations (codex.go)
	Mode        string
	Model       string
	AllowAPIKey bool
}

type Agents struct {
	srv *Server
	cfg AgentConfig

	// hmu orders every agent event against history snapshots (attach/open).
	// Lock order: hmu, then Agents.mu, then Session.mu; never emit while
	// holding Agents.mu or a Session.mu.
	hmu sync.Mutex

	mu       sync.Mutex
	sessions map[string]*Session

	openMu sync.Mutex // opening a past conversation, one at a time (taken before hmu)

	info claudeInfo // usage, limits and commands (claude.go)

	codexCat codexCatalog // what Codex offers (codexoptions.go)
}

type Session struct {
	a       *Agents
	ID      string
	created time.Time

	mu           sync.Mutex
	cmd          *exec.Cmd
	stdin        io.WriteCloser
	claudeID     string // Claude Code's session id (resumable)
	resumeAt     string // next start: resume only up to this assistant message, as a fork
	busy         bool
	pending      map[string]json.RawMessage // permission request id -> tool input
	ctrl         map[string]chan ctrlReply  // raylith's own control requests awaiting replies
	stderr       *tailBuffer
	title        string
	named        bool // title given by you (agent.rename), not taken from the first message
	titleUnsaved bool // named, not yet written to the session file
	mode         string
	model        string
	updated      time.Time
	context      *ContextUsage
	lastAsst     string     // uuid of the latest top-level assistant message (a fork point)
	unpaired     []*UserMsg // sent messages claude hasn't echoed yet (FIFO)
	began        time.Time  // when the turn did, while busy
	userCount    int

	codex      *codexState // Codex's side, once the conversation has talked to Codex
	codexOn    atomic.Bool // Codex talks now, not Claude (switch.go)
	claudeKept agentKept   // Claude's mode and model while Codex talks
	caughtUp   map[string]int
	switched   bool   // has talked to more than one agent
	handoffDue bool   // the agent switched to hasn't been told what happened yet
	keptID     string // its record's id, once it has one (conversations.go)
	histBase   int    // history events dropped from the front (guarded by Agents.hmu)

	deeds deeds // what the agent is doing to the project (activity.go)

	// guarded by a.hmu
	history   []event
	truncated bool
	rec       *record // where it's written down, once Codex took part (conversations.go)
}

// UserMsg is a message you sent. Claude echoes it back with a uuid, which is
// what rewinding to "before this message" needs; forkAt is the assistant
// message before it, where a rewound conversation resumes.
type UserMsg struct {
	Sid     string   `json:"sid"`
	N       int      `json:"n"`
	Text    string   `json:"text"`
	Context []string `json:"context,omitempty"` // labels of attached context, for display
	Images  []Image  `json:"images,omitempty"`
	UUID    string   `json:"uuid,omitempty"`
	ForkAt  string   `json:"forkAt,omitempty"`

	// guarded by Session.mu
	queued bool // sent while claude was on another, and not started on yet
	seen   bool // claude has answered to it, echoed or not
}

type Image struct {
	MediaType string `json:"mediaType"`
	Data      string `json:"data"` // base64
}

type ContextUsage struct {
	Used int `json:"used"`
	Max  int `json:"max"`
	Pct  int `json:"pct"`
}

type ctrlReply struct {
	ok   bool
	data json.RawMessage
	err  string
}

type SessionInfo struct {
	Sid      string        `json:"sid"`
	Title    string        `json:"title"`
	ClaudeID string        `json:"claudeId"` // what opens it again: Claude Code's id for it, or raylithd's own (conversations.go)
	Running  bool          `json:"running"`  // a claude process is alive
	Busy     bool          `json:"busy"`     // a turn is in progress
	Waiting  bool          `json:"waiting"`  // a permission prompt is open
	Mode     string        `json:"mode"`
	Model    string        `json:"model"`
	Created  int64         `json:"created"`
	Updated  int64         `json:"updated"`
	Context  *ContextUsage `json:"context,omitempty"`
	Agent    string        `json:"agent,omitempty"` // "codex"; empty for Claude
	Modes    []Choice      `json:"modes,omitempty"` // what the agent offers, when it isn't Claude
	Models   []Choice      `json:"models,omitempty"`
	Switched bool          `json:"switched,omitempty"` // has talked to more than one agent
	BusyMs   int64         `json:"busyMs,omitempty"`   // how long this turn has been going (no clock is shared)
	Unread   []int         `json:"unread,omitempty"`   // your messages (UserMsg.N) the agent hasn't picked up
}

const maxHistory = 20000 // events per session; partial-text deltas are not kept

func NewAgents(s *Server, cfg AgentConfig) *Agents {
	if cfg.Mode == "" {
		cfg.Mode = "default"
	}
	return &Agents{srv: s, cfg: cfg, sessions: map[string]*Session{}}
}

func registerAgent(s *Server) {
	a := s.agent
	s.handlers["agent.new"] = a.handleNew
	s.handlers["agent.send"] = a.withSession(a.handleSend)
	s.handlers["agent.permission"] = a.withSession(a.handlePermission)
	s.handlers["agent.interrupt"] = a.withSession(a.handleInterrupt)
	s.handlers["agent.stop_running"] = a.handleStopRunning
	s.handlers["agent.config"] = a.withSession(a.handleConfig)
	s.handlers["agent.close"] = a.withSession(a.handleClose)
	s.handlers["agent.rewind"] = a.withSession(a.handleRewind)
	s.handlers["agent.context"] = a.withSession(a.handleContext)
	s.handlers["agent.past"] = a.handlePast
	s.handlers["agent.resumePast"] = a.handleResumePast
	s.handlers["agent.rename"] = a.withSession(a.handleRename)
}

// ---- events -------------------------------------------------------------

func (a *Agents) emit(s *Session, name string, data any, keep bool) {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	ev := event{Event: name, Data: data}
	if keep {
		if len(s.history) >= maxHistory {
			drop := len(s.history) / 10
			s.history = append(s.history[:0], s.history[drop:]...)
			s.truncated, s.histBase = true, s.histBase+drop
		}
		s.history = append(s.history, ev)
		a.keepEvent(s, ev)
	}
	a.srv.broadcastAgent(ev, s.ID)
}

// broadcastStatus tells every attached client what a session is doing.
func (a *Agents) broadcastStatus(s *Session) {
	info := s.Info()
	a.hmu.Lock()
	s.keepAbout()
	a.srv.broadcastAgent(event{Event: "agent.status", Data: info}, "")
	a.hmu.Unlock()
	a.srv.writeState() // records busy, so the app won't replace a daemon mid-turn
}

func (a *Agents) broadcastClosed(sid string) {
	a.hmu.Lock()
	a.srv.broadcastAgent(event{Event: "agent.closed", Data: map[string]string{"sid": sid}}, "")
	a.hmu.Unlock()
}

// attach subscribes c to session status and replies with the live sessions.
func (a *Agents) attach(c *Conn, id int64) {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	a.srv.mu.Lock()
	c.attached = true
	a.srv.mu.Unlock()
	c.send(response{ID: id, Result: map[string]any{"sessions": a.list(), "protocol": protocolVersion}})
}

// open makes c show session sid: it replies with the conversation so far and
// then streams that session's events, atomically with respect to new ones.
func (a *Agents) open(c *Conn, id int64, raw json.RawMessage) {
	p, _ := decode[struct{ Sid string }](raw)
	a.hmu.Lock()
	defer a.hmu.Unlock()
	s := a.get(p.Sid)
	if s == nil {
		c.send(response{ID: id, Error: "that conversation is closed"})
		return
	}
	history := make([]event, len(s.history))
	copy(history, s.history)
	a.srv.mu.Lock()
	c.attached = true
	c.view = s.ID
	a.srv.mu.Unlock()
	c.send(response{ID: id, Result: map[string]any{"session": s.Info(), "history": history, "truncated": s.truncated}})
}

func (a *Agents) get(sid string) *Session {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.sessions[sid]
}

func (a *Agents) all() []*Session {
	a.mu.Lock()
	defer a.mu.Unlock()
	ss := make([]*Session, 0, len(a.sessions))
	for _, s := range a.sessions {
		ss = append(ss, s)
	}
	return ss
}

func (a *Agents) list() []SessionInfo {
	out := []SessionInfo{}
	for _, s := range a.all() {
		out = append(out, s.Info())
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Created < out[j].Created })
	return out
}

// AnyBusy reports whether some session has a turn running (for state + idle exit).
func (a *Agents) AnyBusy() bool {
	for _, s := range a.all() {
		if s.Info().Busy {
			return true
		}
	}
	return false
}

func (a *Agents) StopAll() {
	for _, s := range a.all() {
		s.Stop()
	}
}

func (a *Agents) withSession(fn func(*Session, *Conn, json.RawMessage) (any, error)) handler {
	return func(c *Conn, raw json.RawMessage) (any, error) {
		p, _ := decode[struct{ Sid string }](raw)
		s := a.get(p.Sid)
		if s == nil {
			return nil, errors.New("that conversation is closed")
		}
		return fn(s, c, raw)
	}
}

// ---- sessions -----------------------------------------------------------

func (a *Agents) create(agent, claudeID, mode, model string) *Session {
	s := a.make(agent, claudeID, mode, model)
	a.add(s)
	return s
}

func (a *Agents) add(s *Session) {
	a.mu.Lock()
	a.sessions[s.ID] = s
	a.mu.Unlock()
}

// make is a session nobody can see yet.
func (a *Agents) make(agent, claudeID, mode, model string) *Session {
	var codex *codexState
	if agent == agentCodex {
		// Codex says which modes and models it has once it starts; these wait till then
		codex = &codexState{perms: map[string]codexPerm{}, wantMode: mode, wantModel: model}
		mode, model = "", ""
	} else {
		if mode == "" {
			mode = a.cfg.Mode
		}
		if model == "" {
			model = a.cfg.Model
		}
	}
	now := time.Now()
	s := &Session{
		a: a, ID: randID(), created: now, updated: now,
		claudeID: claudeID, mode: mode, model: model, codex: codex,
		pending: map[string]json.RawMessage{}, ctrl: map[string]chan ctrlReply{},
		caughtUp: map[string]int{},
	}
	s.codexOn.Store(codex != nil)
	return s
}

// beginLocked starts the clock on a turn, unless one's going (s.mu held).
func (s *Session) beginLocked() bool {
	if s.busy {
		return false
	}
	s.busy, s.began = true, time.Now()
	return true
}

// unreadLocked lists your messages the agent hasn't given any sign of yet.
func (s *Session) unreadLocked() []int {
	if s.codexOn.Load() {
		if s.codex.unread > 0 {
			return []int{s.codex.unread}
		}
		return nil
	}
	var out []int
	for _, m := range s.unpaired {
		if !m.seen {
			out = append(out, m.N)
		}
	}
	return out
}

// answeredLocked: claude is saying something, so it has the message its turn
// began with, even one it never echoed. True when that's news.
func (s *Session) answeredLocked() bool {
	news := false
	for _, m := range s.unpaired {
		if !m.queued && !m.seen {
			m.seen, news = true, true
		}
	}
	return news
}

func (s *Session) Info() SessionInfo {
	s.mu.Lock()
	defer s.mu.Unlock()
	info := SessionInfo{
		Sid: s.ID, Title: s.title, ClaudeID: s.claudeID,
		Running: s.cmd != nil, Busy: s.busy, Waiting: len(s.pending) > 0,
		Mode: s.mode, Model: s.model, Context: s.context, Switched: s.switched,
		Created: s.created.UnixMilli(), Updated: s.updated.UnixMilli(),
	}
	if s.keptID != "" {
		info.ClaudeID = s.keptID
	}
	if s.busy {
		info.BusyMs = max(1, time.Since(s.began).Milliseconds())
		info.Unread = s.unreadLocked()
	}
	if s.codexOn.Load() {
		info.Agent, info.Modes, info.Models = agentCodex, s.codex.modes, s.codex.models
		if s.codex.conn == nil && info.Model == "" { // picked, for when Codex starts
			info.Mode, info.Model = s.codex.wantMode, s.codex.wantModel
		}
	}
	return info
}

func (a *Agents) handleNew(c *Conn, raw json.RawMessage) (any, error) {
	p, _ := decode[struct{ Agent, Mode, Model, Title string }](raw)
	if p.Agent != "" && p.Agent != agentCodex {
		return nil, errors.New("unknown agent " + p.Agent)
	}
	s := a.create(p.Agent, "", p.Mode, p.Model)
	if t := cleanTitle(p.Title); t != "" { // named before the first message
		s.mu.Lock()
		s.title, s.named, s.titleUnsaved = t, true, true
		s.mu.Unlock()
	}
	a.broadcastStatus(s)
	return s.Info(), nil
}

func (a *Agents) handleClose(s *Session, c *Conn, _ json.RawMessage) (any, error) {
	s.Stop()
	a.mu.Lock()
	delete(a.sessions, s.ID)
	a.mu.Unlock()
	a.broadcastClosed(s.ID)
	a.srv.writeState()
	return nil, nil
}

// childEnv strips API credentials so claude falls back to its own login
// (your subscription) instead of silently billing an API key.
func (a *Agents) childEnv() []string {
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
	// File checkpoints make "rewind code to before this message" possible.
	return append(env, "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=1")
}

// startLocked launches claude for this session. Caller holds s.mu.
func (s *Session) startLocked() error {
	a := s.a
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
		"--replay-user-messages", // echoes your messages with their uuid (rewind points)
		"--permission-prompt-tool", "stdio",
		"--permission-mode", s.mode,
	}
	if a.suggests(bin) {
		args = append(args, "--prompt-suggestions", "true") // what you might say next, after each turn
	}
	if s.model != "" {
		args = append(args, "--model", s.model)
	}
	if s.claudeID != "" {
		args = append(args, "--resume", s.claudeID)
		if s.resumeAt != "" {
			args = append(args, "--resume-session-at", s.resumeAt, "--fork-session")
		}
	}
	s.resumeAt = ""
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
	s.stderr = &tailBuffer{max: 8 << 10}
	cmd.Stderr = s.stderr
	if err := cmd.Start(); err != nil {
		return err
	}
	s.cmd, s.stdin = cmd, stdin
	// Claude's thinking comes through empty by default in headless mode; ask for
	// the summarized text so the UI can show it. Older CLIs refuse; that's fine.
	s.writeLocked(map[string]any{"type": "control_request", "request_id": "raylith-" + randID(),
		"request": map[string]any{"subtype": "set_max_thinking_tokens", "thinking_display": "summarized"}})
	log.Printf("claude started (session %s, pid %d, resume=%q)", s.ID, cmd.Process.Pid, s.claudeID)
	go s.readLoop(cmd, stdout, s.stderr)
	return nil
}

func (s *Session) ensureRunning() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.cmd != nil {
		return nil
	}
	return s.startLocked()
}

func (s *Session) readLoop(cmd *exec.Cmd, stdout io.Reader, stderr *tailBuffer) {
	r := bufio.NewReaderSize(stdout, 1<<20)
	for {
		line, err := r.ReadBytes('\n')
		if len(bytes.TrimSpace(line)) > 0 {
			s.onLine(cmd, bytes.TrimSpace(line))
		}
		if err != nil {
			break
		}
	}
	err := cmd.Wait()
	s.mu.Lock()
	current := s.cmd == cmd
	if current {
		s.cmd, s.stdin, s.busy = nil, nil, false
		s.pending = map[string]json.RawMessage{}
		s.unpaired = nil
	}
	for id, ch := range s.ctrl {
		ch <- ctrlReply{err: "claude exited"}
		delete(s.ctrl, id)
	}
	s.mu.Unlock()
	if !current {
		return // stopped or replaced on purpose (close, rewind); say nothing
	}
	msg := ""
	if err != nil {
		msg = err.Error()
	}
	log.Printf("claude exited (session %s): %v", s.ID, err)
	s.a.emit(s, "agent.exit", map[string]any{"sid": s.ID, "error": msg, "stderr": stderr.String()}, true)
	s.a.broadcastStatus(s)
}

func (s *Session) onLine(cmd *exec.Cmd, line []byte) {
	var head struct {
		Type            string          `json:"type"`
		Subtype         string          `json:"subtype"`
		SessionID       string          `json:"session_id"`
		RequestID       string          `json:"request_id"`
		Request         json.RawMessage `json:"request"`
		Response        json.RawMessage `json:"response"`
		UUID            string          `json:"uuid"`
		ParentToolUseID *string         `json:"parent_tool_use_id"`
		IsReplay        bool            `json:"isReplay"`
		PermissionMode  string          `json:"permissionMode"`
	}
	if err := json.Unmarshal(line, &head); err != nil {
		log.Printf("claude: non-JSON output: %.200s", line)
		return
	}
	if head.Type == "rate_limit_event" { // plan limits: for every window's status bar (no lock held)
		s.a.noteLimits(line)
	}
	statusChanged := false
	var paired *UserMsg
	s.mu.Lock()
	if s.cmd != cmd { // a process we already let go of (rewind restarts)
		s.mu.Unlock()
		return
	}
	if head.SessionID != "" && head.SessionID != s.claudeID {
		s.claudeID = head.SessionID
		statusChanged = true
	}
	switch head.Type {
	case "control_response":
		// a reply to one of raylith's own requests: not part of the conversation
		var r struct {
			Subtype   string          `json:"subtype"`
			RequestID string          `json:"request_id"`
			Response  json.RawMessage `json:"response"`
			Error     string          `json:"error"`
		}
		json.Unmarshal(head.Response, &r)
		if ch, ok := s.ctrl[r.RequestID]; ok {
			delete(s.ctrl, r.RequestID)
			ch <- ctrlReply{ok: r.Subtype == "success", data: r.Response, err: r.Error}
		}
		s.mu.Unlock()
		return
	case "system":
		if (head.Subtype == "init" || head.Subtype == "status") && head.PermissionMode != "" && head.PermissionMode != s.mode {
			s.mode = head.PermissionMode
			statusChanged = true
		}
	case "assistant":
		if head.ParentToolUseID == nil && head.UUID != "" {
			s.lastAsst = head.UUID
		}
		if head.ParentToolUseID == nil {
			statusChanged = s.answeredLocked()
		}
	case "user":
		if head.IsReplay && head.ParentToolUseID == nil && len(s.unpaired) > 0 {
			// the echo of a message you sent: it becomes a rewind point
			paired = s.unpaired[0]
			s.unpaired = s.unpaired[1:]
			began := s.beginLocked()
			for _, m := range s.unpaired {
				m.queued = m.queued || began // this turn is the echoed one's
			}
			statusChanged = began || !paired.seen
		}
	case "stream_event":
		if head.ParentToolUseID == nil {
			began := s.beginLocked() // a turn of its own accord, say after a background task
			statusChanged = s.answeredLocked() || began
		}
	case "result":
		s.busy = false
		for _, m := range s.unpaired {
			m.queued = false // claude goes on to these
		}
		s.updated = time.Now()
		statusChanged = true
	case "control_request":
		var req struct {
			Subtype string          `json:"subtype"`
			Input   json.RawMessage `json:"input"`
		}
		json.Unmarshal(head.Request, &req)
		if req.Subtype == "can_use_tool" {
			s.pending[head.RequestID] = req.Input
			statusChanged = true
		}
	}
	// lastAsst only moves on assistant lines, so at an echo it is still the
	// assistant message before your message: where a rewind resumes.
	forkAt := s.lastAsst
	s.mu.Unlock()

	if paired != nil {
		// Shown already (agent.user): record its uuid in history and tell viewers.
		s.a.hmu.Lock()
		paired.UUID, paired.ForkAt = head.UUID, forkAt
		s.a.srv.broadcastAgent(event{Event: "agent.user.uuid", Data: map[string]any{"sid": s.ID, "n": paired.N, "uuid": head.UUID, "forkAt": forkAt}}, s.ID)
		s.a.hmu.Unlock()
		if statusChanged {
			s.a.broadcastStatus(s)
		}
		return
	}
	if head.Type == "user" && head.IsReplay {
		return // echoes are never rendered: agent.user already was
	}
	// Partial text deltas are only for live typing; the final message replaces them.
	s.a.emit(s, "agent", map[string]any{"sid": s.ID, "m": lighten(line)}, head.Type != "stream_event")
	s.a.srv.activity.agentDid(&s.deeds, "Claude", head.Type, line)
	if statusChanged {
		s.a.broadcastStatus(s)
	}
	if head.Type == "result" {
		go s.refreshContext()
		go s.saveTitle() // a name given mid-turn, or before the file existed
	}
}

func (s *Session) writeLocked(v any) error {
	if s.stdin == nil {
		return errors.New("claude isn't running")
	}
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	_, err = s.stdin.Write(append(b, '\n'))
	return err
}

// control sends one of Claude Code's control requests and waits for its reply.
func (s *Session) control(req map[string]any, timeout time.Duration) (json.RawMessage, error) {
	id := "raylith-" + randID()
	ch := make(chan ctrlReply, 1)
	s.mu.Lock()
	s.ctrl[id] = ch
	err := s.writeLocked(map[string]any{"type": "control_request", "request_id": id, "request": req})
	if err != nil {
		delete(s.ctrl, id)
	}
	s.mu.Unlock()
	if err != nil {
		return nil, err
	}
	select {
	case r := <-ch:
		if !r.ok {
			if r.err == "" {
				r.err = "claude refused the request"
			}
			return nil, errors.New(r.err)
		}
		return r.data, nil
	case <-time.After(timeout):
		s.mu.Lock()
		delete(s.ctrl, id)
		s.mu.Unlock()
		return nil, fmt.Errorf("claude didn't answer %v in time", req["subtype"])
	}
}

func (s *Session) refreshContext() {
	raw, err := s.control(map[string]any{"subtype": "get_context_usage"}, 15*time.Second)
	if err != nil {
		return
	}
	var r struct {
		TotalTokens int `json:"totalTokens"`
		MaxTokens   int `json:"maxTokens"`
		Percentage  int `json:"percentage"`
	}
	if json.Unmarshal(raw, &r) != nil || r.MaxTokens == 0 {
		return
	}
	s.mu.Lock()
	s.context = &ContextUsage{Used: r.TotalTokens, Max: r.MaxTokens, Pct: r.Percentage}
	s.mu.Unlock()
	s.a.broadcastStatus(s)
}

func (a *Agents) handleContext(s *Session, c *Conn, _ json.RawMessage) (any, error) {
	if !s.isCodex() { // Codex reports it as it goes
		s.refreshContext()
	}
	return s.Info().Context, nil
}

// ---- conversation -------------------------------------------------------

func (a *Agents) handleSend(s *Session, c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Text    string   `json:"text"`
		Prelude string   `json:"prelude"` // editor context etc., sent before the text
		Context []string `json:"context"` // its labels, for display
		Images  []Image  `json:"images"`
	}](raw)
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(p.Text) == "" && len(p.Images) == 0 {
		return nil, errors.New("empty message")
	}
	handoff, undo := s.takeHandoff()
	if handoff != "" {
		p.Prelude = strings.TrimSpace(handoff + "\n\n" + p.Prelude)
	}
	if err := a.sendTo(s, p.Text, p.Prelude, p.Context, p.Images); err != nil {
		undo()
		return nil, err
	}
	return nil, nil
}

// sendTo hands your message to whichever agent talks now.
func (a *Agents) sendTo(s *Session, text, prelude string, context []string, images []Image) error {
	if s.isCodex() {
		return a.codexSend(s, text, prelude, context, images)
	}
	p := struct {
		Text, Prelude string
		Context       []string
		Images        []Image
	}{text, prelude, context, images}
	if err := s.ensureRunning(); err != nil {
		return err
	}
	var content any = p.Text
	if p.Prelude != "" || len(p.Images) > 0 {
		blocks := []map[string]any{}
		for _, im := range p.Images {
			blocks = append(blocks, map[string]any{"type": "image", "source": map[string]any{"type": "base64", "media_type": im.MediaType, "data": im.Data}})
		}
		if p.Prelude != "" {
			blocks = append(blocks, map[string]any{"type": "text", "text": p.Prelude})
		}
		if strings.TrimSpace(p.Text) != "" {
			blocks = append(blocks, map[string]any{"type": "text", "text": p.Text})
		}
		content = blocks
	}
	s.mu.Lock()
	s.userCount++
	msg := &UserMsg{Sid: s.ID, N: s.userCount, Text: p.Text, Context: p.Context, Images: lightImages(p.Images)}
	if s.title == "" {
		s.title = titleFrom(p.Text)
	}
	s.mu.Unlock()
	// Every window (and a later reconnect) shows the message, not just the sender.
	a.emit(s, "agent.user", msg, true)
	s.mu.Lock()
	err := s.writeLocked(map[string]any{
		"type":    "user",
		"message": map[string]any{"role": "user", "content": content},
	})
	if err == nil {
		msg.queued = !s.beginLocked()
		s.unpaired = append(s.unpaired, msg)
		s.updated = time.Now()
	}
	s.mu.Unlock()
	a.broadcastStatus(s)
	return err
}

func titleFrom(text string) string {
	t := strings.Join(strings.Fields(text), " ")
	if r := []rune(t); len(r) > 80 {
		t = string(r[:79]) + "…"
	}
	return t
}

func (a *Agents) handlePermission(s *Session, c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		RequestID    string          `json:"requestId"`
		Allow        bool            `json:"allow"`
		Message      string          `json:"message"`      // deny: tell Claude why / what to do instead
		UpdatedInput json.RawMessage `json:"updatedInput"` // allow: your edited version of the tool input
		Mode         string          `json:"mode"`         // allow: switch permission mode too (plan approval)
	}](raw)
	if err != nil {
		return nil, err
	}
	edited := len(p.UpdatedInput) > 0 && string(p.UpdatedInput) != "null"
	if s.isCodex() {
		return nil, a.codexPermission(s, p.RequestID, p.Allow, edited, p.Message)
	}
	s.mu.Lock()
	input, ok := s.pending[p.RequestID]
	if !ok {
		s.mu.Unlock()
		return nil, errors.New("that permission request is no longer pending")
	}
	delete(s.pending, p.RequestID)
	var decision map[string]any
	if p.Allow {
		if edited {
			input = p.UpdatedInput
		}
		decision = map[string]any{"behavior": "allow", "updatedInput": input}
		if p.Mode != "" {
			decision["updatedPermissions"] = []map[string]any{{"type": "setMode", "mode": p.Mode, "destination": "session"}}
			s.mode = p.Mode
		}
	} else {
		msg := p.Message
		if msg == "" {
			msg = "The user denied this action."
		}
		decision = map[string]any{"behavior": "deny", "message": msg}
	}
	err = s.writeLocked(map[string]any{
		"type": "control_response",
		"response": map[string]any{
			"subtype":    "success",
			"request_id": p.RequestID,
			"response":   decision,
		},
	})
	s.mu.Unlock()
	if err == nil {
		// let every client clear its prompt card
		a.emit(s, "agent.permission.resolved", map[string]any{"sid": s.ID, "requestId": p.RequestID, "allow": p.Allow, "edited": edited && p.Allow, "message": p.Message}, true)
		a.broadcastStatus(s)
	}
	return nil, err
}

// handleInterrupt asks claude to stop the current turn; if it doesn't within a
// few seconds the process is killed (the session stays resumable).
func (a *Agents) handleInterrupt(s *Session, c *Conn, _ json.RawMessage) (any, error) {
	if s.isCodex() {
		return nil, a.codexInterrupt(s)
	}
	s.mu.Lock()
	cmd, turn := s.cmd, s.began
	err := s.writeLocked(map[string]any{
		"type":       "control_request",
		"request_id": "raylith-" + randID(),
		"request":    map[string]any{"subtype": "interrupt"},
	})
	s.mu.Unlock()
	if cmd == nil {
		return nil, nil
	}
	go func() {
		time.Sleep(5 * time.Second)
		s.mu.Lock()
		stuck := s.cmd == cmd && s.busy && s.began.Equal(turn) // not the next message's turn
		s.mu.Unlock()
		if stuck {
			log.Print("interrupt ignored, killing claude")
			cmd.Process.Kill()
		}
	}()
	return nil, err
}

// handleStopRunning stops every conversation's turn, the window having closed
// with the setting to: questions waiting are turned down, and each turn is
// interrupted (so Claude ends the commands it runs; killed if it won't stop).
// Commands running in the terminals end too; their shells stay.
func (a *Agents) handleStopRunning(c *Conn, _ json.RawMessage) (any, error) {
	stopped := a.srv.terms.stopRunning()
	for _, s := range a.all() {
		s.mu.Lock()
		waiting := make([]string, 0, len(s.pending))
		for id := range s.pending {
			waiting = append(waiting, id)
		}
		busy := s.busy
		s.mu.Unlock()
		for _, id := range waiting {
			deny, _ := json.Marshal(map[string]any{"requestId": id, "allow": false, "message": "Stopped: the window was closed."})
			a.handlePermission(s, c, deny)
		}
		if busy || len(waiting) > 0 {
			a.handleInterrupt(s, c, nil)
			stopped++
		}
	}
	return map[string]any{"stopped": stopped}, nil
}

// handleConfig changes the permission mode and/or model, live if claude runs.
func (a *Agents) handleConfig(s *Session, c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Agent, Mode, Model *string }](raw)
	if err != nil {
		return nil, err
	}
	if p.Agent != nil && *p.Agent != s.agentKey() {
		err := a.switchAgent(s, *p.Agent, p.Model)
		return s.Info(), err // the model came with the switch; the mode is the agent's own
	}
	if s.isCodex() {
		err := a.codexConfig(s, p.Mode, p.Model)
		a.broadcastStatus(s)
		return s.Info(), err
	}
	running := s.Info().Running
	if p.Mode != nil {
		if running {
			if _, err := s.control(map[string]any{"subtype": "set_permission_mode", "mode": *p.Mode}, 10*time.Second); err != nil {
				return nil, err
			}
		}
		s.mu.Lock()
		s.mode = *p.Mode
		s.mu.Unlock()
	}
	if p.Model != nil {
		if running {
			req := map[string]any{"subtype": "set_model"}
			if *p.Model != "" {
				req["model"] = *p.Model
			}
			if _, err := s.control(req, 10*time.Second); err != nil {
				return nil, err
			}
		}
		s.mu.Lock()
		s.model = *p.Model
		s.mu.Unlock()
	}
	a.broadcastStatus(s)
	return s.Info(), nil
}

// Stop ends the claude process (the conversation stays resumable).
func (s *Session) Stop() {
	if s.isCodex() {
		s.codexStop()
		return
	}
	s.mu.Lock()
	cmd := s.cmd
	if s.stdin != nil {
		s.stdin.Close()
	}
	s.cmd, s.stdin, s.busy = nil, nil, false
	s.pending = map[string]json.RawMessage{}
	s.unpaired = nil
	s.mu.Unlock()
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

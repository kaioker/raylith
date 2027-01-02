package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"os"
	"regexp"
	"strings"
	"sync"
	"time"
)

// Codex conversations run OpenAI's Codex through codex-acp, which speaks the
// Agent Client Protocol (acp.go). The app shows them like Claude ones
// (codexstream.go), and its plan limits (codexlimits.go); what Codex can't do
// (rewind) it doesn't offer.
//
// Codex signs in on its own: with OPENAI_API_KEY / CODEX_API_KEY in raylithd's
// environment, else ChatGPT in a browser when raylithd runs on this computer,
// else ChatGPT with a code you enter on any device (shown in the conversation).

const agentCodex = "codex"

// Choice is a mode or model an agent offers.
type Choice struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

// codexState is a Codex session's side of Session, guarded by Session.mu.
type codexState struct {
	startMu sync.Mutex // one start at a time; held while Codex starts up

	conn      *acpConn
	thread    string // Codex's own id for the conversation
	canResume bool
	canLoad   bool
	canQuota  bool // says its plan limits (ACP's quota status)
	version   string
	modes     []Choice
	models    []Choice
	modelOpt  string // the config option that picks the model
	perms     map[string]codexPerm
	turnStart time.Time
	unread    int    // the message (UserMsg.N) Codex hasn't answered to yet, 0 for none
	forgot    bool   // it couldn't go on with its thread: it's told the whole story again
	quiet     bool   // replaying an old conversation: show none of it
	wantMode  string // picked before Codex started; set once it has
	wantModel string
}

type codexPerm struct {
	id      json.RawMessage
	options []acpOption
}

type acpOption struct {
	OptionID string `json:"optionId"`
	Name     string `json:"name"`
	Kind     string `json:"kind"`
}

const codexMissing = "Codex isn't installed on this host: Raylith runs it through codex-acp, which isn't on the PATH"

const codexSignIn = "Codex isn't signed in on this host, and this codex-acp offers no way to sign in from here: " +
	"set OPENAI_API_KEY (or CODEX_API_KEY) where raylithd starts on the host, or update codex-acp."

// codexHandler takes what one Codex process sends.
type codexHandler struct {
	s      *Session
	conn   *acpConn
	stream *codexStream
}

func (s *Session) isCodex() bool { return s.codexOn.Load() }

func (s *Session) codexConn() *acpConn {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.codex.conn
}

// ---- starting -------------------------------------------------------------

func codexEnv() []string {
	env := []string{}
	for _, kv := range os.Environ() {
		if !strings.HasPrefix(strings.ToUpper(kv), "CLAUDECODE=") {
			env = append(env, kv)
		}
	}
	return withCodexNode(env)
}

// startCodex runs Codex for this session and opens its conversation.
func (s *Session) startCodex() error {
	cs := s.codex
	cs.startMu.Lock()
	defer cs.startMu.Unlock()
	if s.codexConn() != nil {
		return nil
	}
	bin, err := s.a.findCodex()
	if err != nil {
		return errors.New(codexMissing)
	}
	h := &codexHandler{s: s, stream: newCodexStream()}
	conn, err := startACP(bin, s.a.srv.root, codexEnv(), h, s.codexExited)
	if err != nil {
		return err
	}
	h.conn = conn
	s.mu.Lock()
	cs.conn, s.cmd = conn, conn.cmd
	s.mu.Unlock()
	log.Printf("codex started (session %s, pid %d, thread=%q)", s.ID, conn.cmd.Process.Pid, cs.thread)
	if err := s.codexHandshake(conn); err != nil {
		s.mu.Lock()
		if cs.conn == conn {
			cs.conn, s.cmd = nil, nil
		}
		s.mu.Unlock()
		conn.close()
		return err
	}
	return nil
}

type codexInit struct {
	AgentCapabilities struct {
		LoadSession         bool `json:"loadSession"`
		SessionCapabilities struct {
			Resume json.RawMessage `json:"resume"`
		} `json:"sessionCapabilities"`
		Quota json.RawMessage `json:"quota"`
	} `json:"agentCapabilities"`
	AgentInfo struct {
		Version string `json:"version"`
	} `json:"agentInfo"`
	AuthMethods []struct {
		ID string `json:"id"`
	} `json:"authMethods"`
}

// acpHello is what Raylith tells an agent about itself when it starts.
func acpHello() map[string]any {
	return map[string]any{
		"protocolVersion": 1,
		"clientCapabilities": map[string]any{
			"fs":       map[string]any{"readTextFile": false, "writeTextFile": false},
			"terminal": false,
			// links to open, such as ChatGPT's sign-in page with its one-time code
			"elicitation": map[string]any{"url": map[string]any{}},
		},
		"clientInfo": map[string]any{"name": "raylith", "title": "Raylith"},
	}
}

func (s *Session) codexHandshake(conn *acpConn) error {
	raw, err := conn.call("initialize", acpHello(), 30*time.Second)
	if err != nil {
		return err
	}
	var in codexInit
	if err := json.Unmarshal(raw, &in); err != nil {
		return err
	}
	cs := s.codex
	s.mu.Lock()
	cs.canLoad = in.AgentCapabilities.LoadSession
	cs.canResume = present(in.AgentCapabilities.SessionCapabilities.Resume)
	cs.version = in.AgentInfo.Version
	cs.canQuota = present(in.AgentCapabilities.Quota)
	s.mu.Unlock()
	res, err := s.codexOpen(conn)
	if isAuthError(err) {
		methods := make([]string, 0, len(in.AuthMethods))
		for _, m := range in.AuthMethods {
			methods = append(methods, m.ID)
		}
		if err = s.codexAuth(conn, methods); err != nil {
			return err
		}
		res, err = s.codexOpen(conn)
	}
	if err != nil {
		return err
	}
	s.codexSession(res)
	s.codexApplyWanted(conn)
	s.codexHello()
	if present(in.AgentCapabilities.Quota) {
		go func() {
			if _, err := s.a.askCodexLimits(conn); err != nil {
				log.Printf("codex: limits: %v", err)
			}
		}()
	}
	return nil
}

// present says whether a capability was offered at all.
func present(raw json.RawMessage) bool {
	return len(raw) > 0 && string(raw) != "null"
}

// codexOpen reopens the conversation Codex had, or starts a new one.
func (s *Session) codexOpen(conn *acpConn) (json.RawMessage, error) {
	cs := s.codex
	s.mu.Lock()
	thread, resume, load := cs.thread, cs.canResume, cs.canLoad
	s.mu.Unlock()
	open := map[string]any{"cwd": s.a.srv.root, "mcpServers": []any{}}
	if thread != "" && (resume || load) {
		open["sessionId"] = thread
		method := "session/resume"
		if !resume {
			method = "session/load"
			s.setQuiet(true) // it replays the whole conversation, which the app already has
		}
		res, err := conn.call(method, open, 2*time.Minute)
		s.setQuiet(false)
		if err == nil || isAuthError(err) {
			return res, err
		}
		log.Printf("codex: couldn't reopen %s: %v", thread, err)
		s.note("Codex no longer has its side of this conversation, so it goes by what was said here.")
		s.mu.Lock()
		cs.forgot = true
		s.mu.Unlock()
		delete(open, "sessionId")
	}
	return conn.call("session/new", open, 2*time.Minute)
}

func (s *Session) setQuiet(q bool) {
	s.mu.Lock()
	s.codex.quiet = q
	s.mu.Unlock()
}

func isAuthError(err error) bool {
	var e *acpError
	if !errors.As(err, &e) {
		return false
	}
	return e.Code == -32000 || strings.Contains(strings.ToLower(e.Message), "auth")
}

// codexAuth signs Codex in (see the top of this file for the order).
func (s *Session) codexAuth(conn *acpConn, methods []string) error {
	method, hint := pickAuth(methods, os.Getenv("CODEX_API_KEY") != "", os.Getenv("OPENAI_API_KEY") != "", os.Getenv("SSH_CONNECTION") == "")
	if method == "" {
		return errors.New(codexSignIn)
	}
	if hint != "" {
		s.note(hint)
	}
	if _, err := conn.call("authenticate", map[string]any{"methodId": method}, 10*time.Minute); err != nil {
		return errors.New("Codex couldn't sign in: " + err.Error())
	}
	return nil
}

// pickAuth chooses a sign-in method from those codex-acp offers. Its ids
// changed when it moved to agentclientprotocol: both kinds are known.
func pickAuth(methods []string, codexKey, openaiKey, local bool) (method, hint string) {
	has := func(ids ...string) string {
		for _, m := range methods {
			for _, id := range ids {
				if m == id {
					return m
				}
			}
		}
		return ""
	}
	if m := has("api-key"); m != "" && (codexKey || openaiKey) {
		return m, "" // it reads either variable itself
	}
	if m := has("codex-api-key"); m != "" && codexKey {
		return m, ""
	}
	if m := has("openai-api-key"); m != "" && openaiKey {
		return m, ""
	}
	if m := has("chat-gpt", "chatgpt"); m != "" && local {
		return m, "Sign in to ChatGPT in the browser window that just opened; Codex goes on once you have."
	}
	return has("chat-gpt-device-code"), "" // its link and code come as a request (codexHandler.elicit)
}

type codexOpened struct {
	SessionID string `json:"sessionId"`
	Modes     *struct {
		CurrentModeID  string   `json:"currentModeId"`
		AvailableModes []Choice `json:"availableModes"`
	} `json:"modes"`
	ConfigOptions json.RawMessage `json:"configOptions"`
}

// codexSession takes what session/new (resume, load) answered.
func (s *Session) codexSession(raw json.RawMessage) {
	var o codexOpened
	json.Unmarshal(raw, &o)
	s.mu.Lock()
	if o.SessionID != "" {
		s.codex.thread = o.SessionID
	}
	if o.Modes != nil {
		s.mode = o.Modes.CurrentModeID
		s.codex.modes = o.Modes.AvailableModes
	}
	s.mu.Unlock()
	s.codexOptions(o.ConfigOptions)
	s.a.rememberCodex(readOpened(o))
}

// codexApplyWanted sets the mode and model picked before Codex started.
func (s *Session) codexApplyWanted(conn *acpConn) {
	s.mu.Lock()
	mode, model, thread := s.codex.wantMode, s.codex.wantModel, s.codex.thread
	s.codex.wantMode, s.codex.wantModel = "", ""
	haveMode, haveModel := s.mode, s.model
	s.mu.Unlock()
	if mode != "" && mode != haveMode {
		if _, err := conn.call("session/set_mode", map[string]any{"sessionId": thread, "modeId": mode}, 10*time.Second); err == nil {
			s.mu.Lock()
			s.mode = mode
			s.mu.Unlock()
		}
	}
	if model != "" && model != haveModel {
		s.codexSetModel(conn, model)
	}
}

// codexHello tells the app which agent it is talking to.
func (s *Session) codexHello() {
	s.mu.Lock()
	version, model := s.codex.version, s.model
	for _, m := range s.codex.models {
		if m.ID == model {
			model = m.Name
		}
	}
	s.mu.Unlock()
	s.emitMsg(map[string]any{"type": "system", "subtype": "init", "agent": "Codex", "claude_code_version": version, "model": model})
	s.a.broadcastStatus(s)
}

// note tells whoever is watching something in passing.
func (s *Session) note(text string) {
	s.emitMsg(map[string]any{"type": "system", "subtype": "raylith_note", "text": text})
}

// codexOptions takes Codex's config options: the model choice is one of them.
func (s *Session) codexOptions(raw json.RawMessage) {
	id, models, current := modelChoice(raw)
	if id == "" {
		return
	}
	s.mu.Lock()
	s.codex.modelOpt, s.codex.models, s.model = id, models, current
	s.mu.Unlock()
}

// modelChoice finds the model among Codex's config options: the option's id,
// its choices and the one picked; no id if there's none.
func modelChoice(raw json.RawMessage) (id string, models []Choice, current string) {
	var opts []struct {
		ID           string            `json:"id"`
		Category     string            `json:"category"`
		CurrentValue json.RawMessage   `json:"currentValue"`
		Options      []json.RawMessage `json:"options"`
	}
	if json.Unmarshal(raw, &opts) != nil {
		return "", nil, ""
	}
	for _, o := range opts {
		if o.Category == "model" || o.ID == "model" {
			json.Unmarshal(o.CurrentValue, &current)
			return o.ID, flattenChoices(o.Options), current
		}
	}
	return "", nil, ""
}

// flattenChoices reads a select's options, flat or in groups.
func flattenChoices(items []json.RawMessage) []Choice {
	out := []Choice{}
	for _, it := range items {
		var o struct {
			Value   string            `json:"value"`
			Name    string            `json:"name"`
			Options []json.RawMessage `json:"options"`
		}
		if json.Unmarshal(it, &o) != nil {
			continue
		}
		if o.Value != "" {
			out = append(out, Choice{ID: o.Value, Name: o.Name})
		}
		for _, sub := range o.Options { // a group: one level deep
			var c struct {
				Value string `json:"value"`
				Name  string `json:"name"`
			}
			if json.Unmarshal(sub, &c) == nil && c.Value != "" {
				out = append(out, Choice{ID: c.Value, Name: c.Name})
			}
		}
	}
	return out
}

// codexExited runs when a Codex process has gone.
func (s *Session) codexExited(conn *acpConn, err error) {
	s.mu.Lock()
	current := s.codex.conn == conn
	if current {
		s.codex.conn, s.cmd, s.busy = nil, nil, false
		s.pending = map[string]json.RawMessage{}
		s.codex.perms = map[string]codexPerm{}
	}
	s.mu.Unlock()
	if !current {
		return // stopped on purpose; say nothing
	}
	msg := ""
	if err != nil {
		msg = err.Error()
	}
	log.Printf("codex exited (session %s): %v", s.ID, err)
	s.a.emit(s, "agent.exit", map[string]any{"sid": s.ID, "error": msg, "stderr": conn.stderr.String()}, true)
	s.a.broadcastStatus(s)
}

// codexStop ends Codex for this session (the conversation stays resumable).
func (s *Session) codexStop() {
	s.mu.Lock()
	conn := s.codex.conn
	s.codex.conn, s.cmd, s.busy = nil, nil, false
	s.pending = map[string]json.RawMessage{}
	s.codex.perms = map[string]codexPerm{}
	s.mu.Unlock()
	if conn != nil {
		conn.close()
	}
}

// ---- turns --------------------------------------------------------------

// codexSend shows your message and hands it to Codex. One turn at a time:
// Codex takes no messages while it works.
func (a *Agents) codexSend(s *Session, text, prelude string, context []string, images []Image) error {
	s.mu.Lock()
	if s.busy {
		s.mu.Unlock()
		return errors.New("Codex is still on the last message: wait for it, or press Stop")
	}
	s.userCount++
	msg := &UserMsg{Sid: s.ID, N: s.userCount, Text: text, Context: context, Images: lightImages(images)}
	if s.title == "" {
		s.title = titleFrom(text)
	}
	s.beginLocked()
	s.codex.unread = msg.N
	s.updated = time.Now()
	s.mu.Unlock()
	a.emit(s, "agent.user", msg, true)
	a.broadcastStatus(s)
	go s.codexPrompt(text, prelude, images)
	return nil
}

// codexPrompt starts Codex if it isn't running and sends it a message. It
// runs on its own: signing in can take minutes. Failures end the turn.
func (s *Session) codexPrompt(text, prelude string, images []Image) {
	fail := func(err error) {
		s.mu.Lock()
		s.busy = false
		s.mu.Unlock()
		s.emitMsg(map[string]any{"type": "result", "subtype": "success", "is_error": true, "result": err.Error()})
		s.a.broadcastStatus(s)
	}
	if err := s.startCodex(); err != nil {
		fail(err)
		return
	}
	blocks := []map[string]any{}
	for _, im := range images {
		blocks = append(blocks, map[string]any{"type": "image", "mimeType": im.MediaType, "data": im.Data})
	}
	for _, t := range []string{s.retell(), prelude, text} {
		if strings.TrimSpace(t) != "" {
			blocks = append(blocks, map[string]any{"type": "text", "text": t})
		}
	}
	s.mu.Lock()
	conn, thread := s.codex.conn, s.codex.thread
	s.codex.turnStart = time.Now()
	s.mu.Unlock()
	if conn == nil {
		fail(errors.New("Codex stopped"))
		return
	}
	err := conn.start("session/prompt", map[string]any{"sessionId": thread, "prompt": blocks}, func(r json.RawMessage, err error) {
		s.codexTurnEnd(conn, r, err)
	})
	if err != nil {
		fail(err)
	}
}

// codexTurnEnd runs (on the handling goroutine) when Codex answers a prompt.
func (s *Session) codexTurnEnd(conn *acpConn, raw json.RawMessage, err error) {
	s.mu.Lock()
	current := s.codex.conn == conn
	if current {
		s.busy = false
		s.updated = time.Now()
	}
	start := s.codex.turnStart
	s.mu.Unlock()
	if !current {
		return
	}
	if h, ok := conn.handler.(*codexHandler); ok {
		h.stream.endTurn(s)
	}
	res := map[string]any{"type": "result", "subtype": "success", "duration_ms": time.Since(start).Milliseconds()}
	var r struct {
		StopReason string `json:"stopReason"`
	}
	json.Unmarshal(raw, &r)
	switch {
	case err != nil:
		res["is_error"], res["result"] = true, err.Error()
	case r.StopReason == "cancelled":
		res["is_error"], res["result"] = true, "stopped"
	case r.StopReason == "max_tokens":
		res["is_error"], res["result"] = true, "Codex reached its output limit"
	case r.StopReason == "refusal":
		res["is_error"], res["result"] = true, "Codex refused"
	}
	s.emitMsg(res)
	s.a.broadcastStatus(s)
}

// codexPermission answers a permission request with Codex's own option.
func (a *Agents) codexPermission(s *Session, rid string, allow, edited bool, reason string) error {
	if allow && edited {
		return errors.New("Codex can't take a changed version: allow or deny it as it is, then tell it what to change")
	}
	s.mu.Lock()
	perm, ok := s.codex.perms[rid]
	conn := s.codex.conn
	delete(s.codex.perms, rid)
	delete(s.pending, rid)
	s.mu.Unlock()
	if !ok || conn == nil {
		return errors.New("that permission request is no longer pending")
	}
	want := "reject_once"
	if allow {
		want = "allow_once"
	}
	if err := conn.reply(perm.id, map[string]any{"outcome": map[string]any{"outcome": "selected", "optionId": pickOption(perm.options, want)}}); err != nil {
		return err
	}
	if !allow && strings.TrimSpace(reason) != "" {
		s.note("Codex can't take a reason with a refusal: send it as a message once this turn ends.")
	}
	a.emit(s, "agent.permission.resolved", map[string]any{"sid": s.ID, "requestId": rid, "allow": allow, "edited": false, "message": reason}, true)
	a.broadcastStatus(s)
	return nil
}

// pickOption finds the option of kind want, else one that says the same.
func pickOption(opts []acpOption, want string) string {
	for _, o := range opts {
		if o.Kind == want {
			return o.OptionID
		}
	}
	prefix := strings.SplitN(want, "_", 2)[0] // allow or reject
	for _, o := range opts {
		if strings.HasPrefix(o.Kind, prefix) {
			return o.OptionID
		}
	}
	return want
}

// codexInterrupt cancels the turn; its open permission requests go with it.
func (a *Agents) codexInterrupt(s *Session) error {
	s.mu.Lock()
	conn, thread := s.codex.conn, s.codex.thread
	perms := s.codex.perms
	s.codex.perms = map[string]codexPerm{}
	for rid := range perms {
		delete(s.pending, rid)
	}
	s.mu.Unlock()
	if conn == nil {
		return nil
	}
	err := conn.notify("session/cancel", map[string]any{"sessionId": thread})
	for rid, p := range perms {
		conn.reply(p.id, map[string]any{"outcome": map[string]any{"outcome": "cancelled"}})
		a.emit(s, "agent.permission.resolved", map[string]any{"sid": s.ID, "requestId": rid, "allow": false}, true)
	}
	a.broadcastStatus(s)
	return err
}

// codexConfig changes the mode and/or model: now if Codex runs, else when it starts.
func (a *Agents) codexConfig(s *Session, mode, model *string) error {
	conn := s.codexConn()
	s.mu.Lock()
	thread := s.codex.thread
	if conn == nil {
		if mode != nil {
			s.codex.wantMode = *mode
		}
		if model != nil {
			s.codex.wantModel = *model
		}
	}
	s.mu.Unlock()
	if conn == nil {
		return nil
	}
	if mode != nil {
		if _, err := conn.call("session/set_mode", map[string]any{"sessionId": thread, "modeId": *mode}, 10*time.Second); err != nil {
			return err
		}
		s.mu.Lock()
		s.mode = *mode
		s.mu.Unlock()
	}
	if model != nil {
		return s.codexSetModel(conn, *model)
	}
	return nil
}

func (s *Session) codexSetModel(conn *acpConn, model string) error {
	s.mu.Lock()
	thread, opt := s.codex.thread, s.codex.modelOpt
	s.mu.Unlock()
	if opt == "" {
		return errors.New("Codex offers no choice of model here")
	}
	raw, err := conn.call("session/set_config_option", map[string]any{"sessionId": thread, "configId": opt, "value": model}, 10*time.Second)
	if err != nil {
		return err
	}
	var r struct {
		ConfigOptions json.RawMessage `json:"configOptions"`
	}
	json.Unmarshal(raw, &r)
	s.codexOptions(r.ConfigOptions)
	return nil
}

// ---- what Codex sends -----------------------------------------------------

func (h *codexHandler) notify(method string, params json.RawMessage) {
	if method == "quota/status_update" {
		if _, err := h.s.a.noteCodexQuota(params); err != nil {
			log.Printf("codex: limits update: %v", err)
		}
		return
	}
	if method != "session/update" {
		return
	}
	var p struct {
		Update json.RawMessage `json:"update"`
	}
	if json.Unmarshal(params, &p) != nil {
		return
	}
	h.update(p.Update)
}

// codexAnswered: Codex is saying or doing something, so it has your message.
func (s *Session) codexAnswered() {
	s.mu.Lock()
	news := s.codex.unread > 0
	s.codex.unread = 0
	s.mu.Unlock()
	if news {
		s.a.broadcastStatus(s)
	}
}

func (h *codexHandler) update(raw json.RawMessage) {
	s := h.s
	var u struct {
		Kind          string          `json:"sessionUpdate"`
		Content       json.RawMessage `json:"content"`
		CurrentModeID string          `json:"currentModeId"`
		ConfigOptions json.RawMessage `json:"configOptions"`
		Used          int             `json:"used"`
		Size          int             `json:"size"`
		Commands      []struct {
			Name string `json:"name"`
		} `json:"availableCommands"`
	}
	if json.Unmarshal(raw, &u) != nil {
		return
	}
	s.mu.Lock()
	stale, quiet := s.codex.conn != h.conn, s.codex.quiet
	s.mu.Unlock()
	if stale {
		return // a process this session already let go of
	}
	switch u.Kind {
	case "current_mode_update":
		s.mu.Lock()
		s.mode = u.CurrentModeID
		s.mu.Unlock()
		s.a.broadcastStatus(s)
	case "config_option_update":
		s.codexOptions(u.ConfigOptions)
		s.a.broadcastStatus(s)
	case "usage_update":
		h.usage(u.Used, u.Size)
	}
	if quiet {
		return
	}
	switch u.Kind {
	case "agent_message_chunk", "agent_thought_chunk", "tool_call", "tool_call_update", "plan":
		s.codexAnswered()
	}
	switch u.Kind {
	case "agent_message_chunk":
		h.stream.say(s, chunkText(u.Content))
	case "agent_thought_chunk":
		h.stream.think(s, chunkText(u.Content))
	case "tool_call", "tool_call_update":
		h.stream.tool(s, raw)
	case "plan":
		h.stream.plan(s, raw)
	case "available_commands_update":
		names := make([]string, 0, len(u.Commands))
		for _, c := range u.Commands {
			names = append(names, c.Name)
		}
		s.emitMsg(map[string]any{"type": "system", "subtype": "commands", "slash_commands": names})
	}
}

func chunkText(raw json.RawMessage) string {
	var c struct {
		Type string `json:"type"`
		Text string `json:"text"`
	}
	if json.Unmarshal(raw, &c) != nil || c.Type != "text" {
		return ""
	}
	return c.Text
}

func (h *codexHandler) usage(used, size int) {
	if size <= 0 {
		return
	}
	s := h.s
	s.mu.Lock()
	s.context = &ContextUsage{Used: used, Max: size, Pct: used * 100 / size}
	s.mu.Unlock()
	s.a.broadcastStatus(s)
}

func (h *codexHandler) request(id json.RawMessage, method string, params json.RawMessage) {
	switch method {
	case "session/request_permission":
		h.permission(id, params)
	case "elicitation/create":
		h.elicit(id, params)
	default:
		h.conn.replyError(id, -32601, "Raylith doesn't offer "+method)
	}
}

// elicit shows a link Codex wants opened (ChatGPT's sign-in page and its
// code), in the conversation, and says it was shown.
var deviceCode = regexp.MustCompile(`\b[0-9A-Z]{4}-[0-9A-Z]{4,5}\b`)

func (h *codexHandler) elicit(id json.RawMessage, params json.RawMessage) {
	var p struct {
		Mode    string `json:"mode"`
		URL     string `json:"url"`
		Message string `json:"message"`
	}
	if json.Unmarshal(params, &p) != nil || p.Mode != "url" || p.URL == "" {
		h.conn.reply(id, map[string]any{"action": "decline"})
		return
	}
	h.s.emitMsg(assistant(map[string]any{"type": "text", "text": fmt.Sprintf("**%s**\n\n[%s](%s)", p.Message, p.URL, p.URL)}))
	// the window showing it opens the page, with the code to paste there copied
	h.s.a.hmu.Lock()
	h.s.a.srv.broadcastAgent(event{Event: "agent.page", Data: map[string]any{"sid": h.s.ID, "url": p.URL, "code": deviceCode.FindString(p.Message)}}, h.s.ID)
	h.s.a.hmu.Unlock()
	h.conn.reply(id, map[string]any{"action": "accept"})
}

func (h *codexHandler) permission(id json.RawMessage, params json.RawMessage) {
	h.s.codexAnswered()
	s := h.s
	var p struct {
		ToolCall json.RawMessage `json:"toolCall"`
		Options  []acpOption     `json:"options"`
	}
	if err := json.Unmarshal(params, &p); err != nil {
		h.conn.replyError(id, -32602, err.Error())
		return
	}
	t := h.stream.tool(s, p.ToolCall)
	rows := t.rows()
	name, input, about := rows[0].Name, rows[0].Input, t.Title
	if len(rows) > 1 { // each file's row above says what changes in it
		about = fmt.Sprintf("%d files", len(rows))
	}
	in, _ := json.Marshal(input)
	rid := "acp-" + strings.Trim(string(id), `"`)
	s.mu.Lock()
	s.pending[rid] = in
	s.codex.perms[rid] = codexPerm{id: id, options: p.Options}
	s.mu.Unlock()
	s.emitMsg(map[string]any{"type": "control_request", "request_id": rid, "request": map[string]any{
		"subtype": "can_use_tool", "tool_name": name, "input": input, "description": about, "tool_use_id": t.ID,
	}})
	s.a.broadcastStatus(s)
}

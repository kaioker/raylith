package main

import (
	"encoding/json"
	"errors"
	"os"
	"strings"
	"sync"
	"time"
)

// What Codex offers, for a new conversation's menus before Codex has started
// for it: asked once, then taken from each conversation that opens.

// CodexOptions are the modes and models Codex offers, and the ones it starts with.
type CodexOptions struct {
	Modes  []Choice `json:"modes"`
	Models []Choice `json:"models"`
	Mode   string   `json:"mode"`
	Model  string   `json:"model"`
}

// codexCatalog keeps the last CodexOptions seen.
type codexCatalog struct {
	ask  sync.Mutex // one Codex asked at a time
	mu   sync.Mutex
	last *CodexOptions
}

func (o CodexOptions) empty() bool { return len(o.Modes) == 0 && len(o.Models) == 0 }

func readOpened(o codexOpened) CodexOptions {
	var c CodexOptions
	if o.Modes != nil {
		c.Mode, c.Modes = o.Modes.CurrentModeID, o.Modes.AvailableModes
	}
	_, c.Models, c.Model = modelChoice(o.ConfigOptions)
	return c
}

func (a *Agents) rememberCodex(o CodexOptions) {
	if o.empty() {
		return
	}
	a.codexCat.mu.Lock()
	a.codexCat.last = &o
	a.codexCat.mu.Unlock()
}

func (a *Agents) rememberedCodex() (CodexOptions, bool) {
	a.codexCat.mu.Lock()
	defer a.codexCat.mu.Unlock()
	if a.codexCat.last == nil {
		return CodexOptions{}, false
	}
	return *a.codexCat.last, true
}

// handleCodexOptions answers codex.options: empty lists if Codex isn't
// signed in yet (its first conversation signs it in).
func (a *Agents) handleCodexOptions(_ *Conn, _ json.RawMessage) (any, error) {
	if o, ok := a.rememberedCodex(); ok {
		return o, nil
	}
	a.codexCat.ask.Lock()
	defer a.codexCat.ask.Unlock()
	if o, ok := a.rememberedCodex(); ok { // asked while we waited
		return o, nil
	}
	o, err := a.askCodex()
	if err != nil {
		return nil, err
	}
	a.rememberCodex(o)
	return o, nil
}

// askCodex starts Codex just to open a conversation and read what it offers,
// then closes both.
func (a *Agents) askCodex() (CodexOptions, error) {
	bin, err := findClaude(a.cfg.CodexBin)
	if err != nil {
		return CodexOptions{}, errors.New(codexMissing)
	}
	conn, err := startACP(bin, a.srv.root, codexEnv(), acpIgnore{}, func(*acpConn, error) {})
	if err != nil {
		return CodexOptions{}, err
	}
	defer conn.close()
	hello, err := conn.call("initialize", acpHello(), 30*time.Second)
	if err != nil {
		return CodexOptions{}, err
	}
	open := map[string]any{"cwd": a.srv.root, "mcpServers": []any{}}
	raw, err := conn.call("session/new", open, time.Minute)
	if isAuthError(err) && keySignIn(conn, hello) {
		raw, err = conn.call("session/new", open, time.Minute)
	}
	if isAuthError(err) {
		return CodexOptions{}, nil // the first conversation signs in, by browser or code
	}
	if err != nil {
		return CodexOptions{}, err
	}
	var o codexOpened
	if err := json.Unmarshal(raw, &o); err != nil {
		return CodexOptions{}, err
	}
	if o.SessionID != "" { // best effort: an agent without close drops it on exit
		conn.call("session/close", map[string]any{"sessionId": o.SessionID}, 5*time.Second)
	}
	return readOpened(o), nil
}

// keySignIn signs Codex in with an API key from the environment, if there's
// one it takes; never by browser or code, which want someone watching.
func keySignIn(conn *acpConn, hello json.RawMessage) bool {
	var in codexInit
	if json.Unmarshal(hello, &in) != nil {
		return false
	}
	methods := make([]string, 0, len(in.AuthMethods))
	for _, m := range in.AuthMethods {
		methods = append(methods, m.ID)
	}
	method, _ := pickAuth(methods, os.Getenv("CODEX_API_KEY") != "", os.Getenv("OPENAI_API_KEY") != "", false)
	if method == "" || strings.Contains(method, "chat") {
		return false
	}
	_, err := conn.call("authenticate", map[string]any{"methodId": method}, 30*time.Second)
	return err == nil
}

// acpIgnore takes nothing from an agent that is only being asked what it offers.
type acpIgnore struct{}

func (acpIgnore) notify(string, json.RawMessage)                   {}
func (acpIgnore) request(json.RawMessage, string, json.RawMessage) {}

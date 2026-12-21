package main

import (
	"crypto/subtle"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"runtime"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
)

// Wire protocol (JSON text frames):
//   client -> daemon  {"id": 1, "method": "fs.read", "params": {...}}
//   daemon -> client  {"id": 1, "result": ...} | {"id": 1, "error": "..."}
//   daemon -> client  {"event": "fs.changed", "data": ...}   (pushed, broadcast)
//
// Agent events go only to connections that attached (agent.attach returns the
// live sessions); a session's conversation events go only to connections
// viewing it (agent.open returns the conversation so far). The daemon outlives
// app connections, so a client that reconnects can catch up.

type request struct {
	ID     int64           `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

type response struct {
	ID     int64  `json:"id"`
	Result any    `json:"result,omitempty"`
	Error  string `json:"error,omitempty"`
}

type event struct {
	Event string `json:"event"`
	Data  any    `json:"data"`
}

type handler func(c *Conn, params json.RawMessage) (any, error)

type Server struct {
	root     string
	token    string
	agent    *Agents
	watcher  *Watcher
	handlers map[string]handler

	mu    sync.Mutex
	conns map[*Conn]struct{}

	smu   sync.Mutex // guards state and its file
	state stateInfo

	index fileIndex // for fs.find

	layout layoutStore // what the window had open (layout.go)

	idleExit atomic.Int64 // how long idle before exiting (state.go); never: off

	// where the open conversations are noted on exit and found on start (reopen.go); "" = not kept
	openPath string
}

type Conn struct {
	srv *Server
	ws  *websocket.Conn
	wmu sync.Mutex

	tmu   sync.Mutex
	terms map[int]*Term

	attached bool   // receives agent status events (agent.attach/open; under srv.mu)
	view     string // the session whose conversation it shows (agent.open)
}

var upgrader = websocket.Upgrader{
	ReadBufferSize:  64 << 10,
	WriteBufferSize: 64 << 10,
	// The token is the auth; the native client is no browser and sends no fixed origin.
	CheckOrigin: func(r *http.Request) bool { return true },
}

func NewServer(root, token string, ac AgentConfig) *Server {
	s := &Server{root: root, token: token, conns: map[*Conn]struct{}{}}
	s.agent = NewAgents(s, ac)
	s.watcher = StartWatcher(s, raiseFileLimit())
	s.handlers = map[string]handler{
		"info":        s.handleInfo,
		"daemon.idle": s.handleIdle,
	}
	registerFS(s)
	registerTerm(s)
	registerLayout(s)
	registerGit(s)
	registerGitHub(s)
	registerAgent(s)
	registerClaude(s)
	registerCodex(s)
	registerCodexLimits(s)
	return s
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path != "/ws" {
		http.NotFound(w, r)
		return
	}
	if subtle.ConstantTimeCompare([]byte(r.URL.Query().Get("token")), []byte(s.token)) != 1 {
		http.Error(w, "bad token", http.StatusUnauthorized)
		return
	}
	ws, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return
	}
	ws.SetReadLimit(64 << 20)
	c := &Conn{srv: s, ws: ws, terms: map[int]*Term{}}
	s.mu.Lock()
	s.conns[c] = struct{}{}
	s.mu.Unlock()
	log.Printf("client connected (%s)", r.RemoteAddr)

	defer func() {
		s.mu.Lock()
		delete(s.conns, c)
		s.mu.Unlock()
		c.closeTerms()
		ws.Close()
		log.Print("client disconnected")
	}()

	for {
		var req request
		if err := ws.ReadJSON(&req); err != nil {
			return
		}
		// Keystrokes and resizes must stay in order and are cheap: run inline.
		// Everything else (disk, git, agent) runs concurrently.
		switch req.Method { // these reply themselves, in order with agent events
		case "agent.attach":
			s.agent.attach(c, req.ID)
			continue
		case "agent.open":
			s.agent.open(c, req.ID, req.Params)
			continue
		}
		if req.Method == "term.input" || req.Method == "term.resize" {
			c.dispatch(req)
		} else {
			go c.dispatch(req)
		}
	}
}

func (c *Conn) dispatch(req request) {
	h, ok := c.srv.handlers[req.Method]
	if !ok {
		c.send(response{ID: req.ID, Error: "unknown method " + req.Method})
		return
	}
	result, err := h(c, req.Params)
	if err != nil {
		c.send(response{ID: req.ID, Error: err.Error()})
		return
	}
	if result == nil {
		result = true
	}
	c.send(response{ID: req.ID, Result: result})
}

func (c *Conn) send(v any) {
	c.wmu.Lock()
	defer c.wmu.Unlock()
	// A stalled client must not hold up the agent (events are sent in order under a lock).
	c.ws.SetWriteDeadline(time.Now().Add(15 * time.Second))
	if err := c.ws.WriteJSON(v); err != nil {
		c.ws.Close()
	}
}

// Broadcast pushes an event to every connected client.
func (s *Server) Broadcast(name string, data any) {
	s.mu.Lock()
	conns := make([]*Conn, 0, len(s.conns))
	for c := range s.conns {
		conns = append(conns, c)
	}
	s.mu.Unlock()
	for _, c := range conns {
		c.send(event{Event: name, Data: data})
	}
}

// broadcastAgent pushes an agent event to the connections that attached and,
// for a conversation event (sid set), view that session. Callers hold
// agent.hmu, which keeps events in order with history snapshots.
func (s *Server) broadcastAgent(ev event, sid string) {
	s.mu.Lock()
	conns := make([]*Conn, 0, len(s.conns))
	for c := range s.conns {
		if c.attached && (sid == "" || c.view == sid) {
			conns = append(conns, c)
		}
	}
	s.mu.Unlock()
	for _, c := range conns {
		c.send(ev)
	}
}

func (s *Server) Shutdown() {
	s.removeState() // first, so a window connecting now starts a new daemon rather than this one
	s.agent.saveOpen(s.openPath)
	s.agent.StopAll()
	s.mu.Lock()
	for c := range s.conns {
		c.closeTerms()
	}
	s.mu.Unlock()
}

func (s *Server) handleInfo(c *Conn, _ json.RawMessage) (any, error) {
	host, _ := os.Hostname()
	return map[string]any{
		"root":     s.root,
		"os":       runtime.GOOS,
		"hostname": host,
		"version":  protocolVersion,
		"build":    s.state.Tag, // the app's id for this daemon's build: its hash
	}, nil
}

func decode[T any](raw json.RawMessage) (T, error) {
	var v T
	if len(raw) == 0 {
		return v, nil
	}
	if err := json.Unmarshal(raw, &v); err != nil {
		return v, fmt.Errorf("bad params: %w", err)
	}
	return v, nil
}

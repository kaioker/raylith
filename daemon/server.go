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

	"github.com/gorilla/websocket"
)

// Wire protocol (JSON text frames):
//   client -> daemon  {"id": 1, "method": "fs.read", "params": {...}}
//   daemon -> client  {"id": 1, "result": ...} | {"id": 1, "error": "..."}
//   daemon -> client  {"event": "fs.changed", "data": ...}   (pushed, broadcast)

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
	agent    *Agent
	watcher  *Watcher
	handlers map[string]handler

	mu    sync.Mutex
	conns map[*Conn]struct{}
}

type Conn struct {
	srv *Server
	ws  *websocket.Conn
	wmu sync.Mutex

	tmu   sync.Mutex
	terms map[int]*Term
}

var upgrader = websocket.Upgrader{
	ReadBufferSize:  64 << 10,
	WriteBufferSize: 64 << 10,
	// The token is the auth; origins differ per platform (tauri://, http://tauri.localhost, vite dev).
	CheckOrigin: func(r *http.Request) bool { return true },
}

func NewServer(root, token string, ac AgentConfig) *Server {
	s := &Server{root: root, token: token, conns: map[*Conn]struct{}{}}
	s.agent = NewAgent(s, ac)
	s.watcher = StartWatcher(s)
	s.handlers = map[string]handler{
		"info": s.handleInfo,
	}
	registerFS(s)
	registerTerm(s)
	registerGit(s)
	registerAgent(s)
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

	// Tell the new client where the agent stands.
	c.send(event{Event: "agent.status", Data: s.agent.Status()})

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

func (s *Server) Shutdown() {
	s.agent.Stop()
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

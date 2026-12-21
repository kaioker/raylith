package main

import (
	"encoding/json"
	"log"
	"os"
	"path/filepath"
	"time"
)

// stateInfo is what the app reads from <project>/.raylith/daemon.json to find
// a daemon that is already running and connect to it instead of starting one.
// Written as one line, mode 0600 (it holds the token).
type stateInfo struct {
	path  string
	Pid   int    `json:"pid"`
	Addr  string `json:"addr"`
	Token string `json:"token"`
	Tag   string `json:"tag"`
	Root  string `json:"root"`
	Busy  bool   `json:"busy"` // a Claude turn is running: replacing this daemon would kill it
}

// ensureRaylithDir creates a project's .raylith folder with a "*" .gitignore,
// so Raylith's own files (trash, state, log, the daemon) never show up as
// changes in the user's repo. The SSH installer writes the same file; this
// covers local mode and anything else that creates the folder first.
func ensureRaylithDir(dir string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	gi := filepath.Join(dir, ".gitignore")
	if _, err := os.Stat(gi); os.IsNotExist(err) {
		return os.WriteFile(gi, []byte("*\n"), 0o644)
	}
	return nil
}

func (s *Server) writeState() {
	s.smu.Lock()
	defer s.smu.Unlock()
	if s.state.path == "" {
		return
	}
	s.state.Busy = s.agent.AnyBusy()
	if dir := filepath.Dir(s.state.path); filepath.Base(dir) == ".raylith" {
		ensureRaylithDir(dir)
	}
	b, _ := json.Marshal(s.state)
	tmp := s.state.path + ".tmp"
	if err := os.WriteFile(tmp, append(b, '\n'), 0o600); err != nil {
		log.Printf("state file: %v", err)
		return
	}
	if err := os.Rename(tmp, s.state.path); err != nil {
		log.Printf("state file: %v", err)
	}
}

func (s *Server) removeState() {
	s.smu.Lock()
	defer s.smu.Unlock()
	if s.state.path == "" {
		return
	}
	// Only remove it if it is still ours (a newer daemon may have replaced it).
	if b, err := os.ReadFile(s.state.path); err == nil {
		var cur stateInfo
		if json.Unmarshal(b, &cur) == nil && cur.Pid != s.state.Pid {
			return
		}
	}
	os.Remove(s.state.path)
}

// watchIdle calls quit once there have been no clients, no running turn and no
// question waiting for you for the whole of idle (checked every few seconds).
// idle: no window is connected, and no conversation is working or waiting for you.
func (s *Server) idle() bool {
	s.mu.Lock()
	clients := len(s.conns)
	s.mu.Unlock()
	if clients > 0 {
		return false
	}
	for _, i := range s.agent.list() {
		if i.Busy || i.Waiting {
			return false
		}
	}
	return true
}

func (s *Server) watchIdle(idle time.Duration, quit func()) {
	var since time.Time
	for range time.Tick(min(idle/4, 10*time.Second)) {
		if !s.idle() {
			since = time.Time{}
			continue
		}
		if since.IsZero() {
			since = time.Now()
		} else if time.Since(since) >= idle {
			quit()
			return
		}
	}
}

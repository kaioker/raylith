package main

import (
	"encoding/json"
	"fmt"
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
	Busy  bool   `json:"busy"` // a Claude turn or a terminal's command is running: replacing this daemon would kill it
}

// ensureRaylithDir creates a project's .raylith folder with a "*" .gitignore,
// so Raylith's own files (trash, state, log, the daemon) never show up as
// changes in the user's repo. The SSH installer writes the same file; this
// covers local mode and anything else that creates the folder first.
//
// Only this account can open it: it holds the program that runs as you, its
// token, and files you deleted or attached, and the project may be a website's
// public folder.
func ensureRaylithDir(dir string) error {
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	if st, err := os.Stat(dir); err == nil && st.Mode().Perm()&0o077 != 0 {
		os.Chmod(dir, 0o700) // made by an older version; not ours to change if it's someone else's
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
	s.state.Busy = s.agent.AnyBusy() || s.termBusy.Load()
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
	s.state.path = "" // on its way out: nothing writes it again
}

// idle: no window is connected, no conversation is working or waiting for you,
// and no command is running in a terminal.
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
	return !s.termBusy.Load()
}

// watchTerms notes whether a command is running in a terminal, in the state
// file too: the app doesn't replace a daemon in the middle of one.
func (s *Server) watchTerms() {
	if now := s.terms.working(); s.termBusy.Swap(now) != now {
		s.writeState()
	}
}

// never: an idle exit that's off.
const never = time.Duration(-1)

// setIdleExit changes how long the daemon waits, idle, before it exits: never,
// or 0 for as soon as nothing is running (the app sends its setting, live).
func (s *Server) setIdleExit(d time.Duration) {
	s.idleExit.Store(int64(d))
}

// watchIdle calls quit once there have been no clients, no running turn or
// command and no question waiting for you for the whole of the idle exit
// (checked each second).
func (s *Server) watchIdle(quit func(time.Duration)) {
	var since time.Time
	for range time.Tick(time.Second) {
		s.watchTerms()
		d := time.Duration(s.idleExit.Load())
		if d < 0 || !s.idle() {
			since = time.Time{}
			continue
		}
		if since.IsZero() {
			since = time.Now()
		}
		if time.Since(since) >= d {
			quit(d)
			return
		}
	}
}

// handleIdle takes the app's setting: a duration ("24h", "0s") or "never".
func (s *Server) handleIdle(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		IdleExit string `json:"idleExit"`
	}](raw)
	if err != nil {
		return nil, err
	}
	d, err := parseIdle(p.IdleExit)
	if err != nil {
		return nil, err
	}
	s.setIdleExit(d)
	return map[string]any{}, nil
}

func parseIdle(v string) (time.Duration, error) {
	if v == "never" {
		return never, nil
	}
	d, err := time.ParseDuration(v)
	if err != nil || d < 0 {
		return 0, fmt.Errorf("not a time to wait: %q", v)
	}
	return d, nil
}

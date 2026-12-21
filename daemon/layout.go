package main

import (
	"encoding/json"
	"errors"
	"sync"
)

// What the project's window had open (its tabs, terminal, folders), as the app
// says it: kept while this daemon runs, so a window connecting again within its
// 24 hours opens as it was, from either computer. The daemon doesn't read it.
type layoutStore struct {
	mu   sync.Mutex
	data json.RawMessage
}

// The most it keeps: a window's tabs and folders are a few KB.
const maxLayout = 256 << 10

func registerLayout(s *Server) {
	s.handlers["layout.get"] = func(c *Conn, _ json.RawMessage) (any, error) {
		s.layout.mu.Lock()
		defer s.layout.mu.Unlock()
		if s.layout.data == nil {
			return map[string]any{}, nil
		}
		return map[string]any{"layout": s.layout.data}, nil
	}
	s.handlers["layout.set"] = func(c *Conn, raw json.RawMessage) (any, error) {
		req, err := decode[struct {
			Layout json.RawMessage `json:"layout"`
		}](raw)
		if err != nil {
			return nil, err
		}
		if len(req.Layout) > maxLayout {
			return nil, errors.New("layout too large")
		}
		s.layout.mu.Lock()
		s.layout.data = append(json.RawMessage(nil), req.Layout...)
		s.layout.mu.Unlock()
		return map[string]any{}, nil
	}
}

package main

// Conversation names you give in the editor (double-click the Claude tab).
// Claude Code keeps its own names (/rename) as "custom-title" lines in the
// session file; raylith appends the same line, so a name survives reconnects
// and daemon restarts, and shows in `claude --resume` too.

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"log"
	"os"
	"path/filepath"
	"strings"
)

const (
	maxTitleRunes = 200
	maxTitleScan  = 64 << 20 // bytes of a session file read for its name
	maxLineBytes  = 16 << 20 // longer lines (huge tool results) are skipped
)

type customTitleLine struct {
	Type        string `json:"type"`
	CustomTitle string `json:"customTitle"`
	SessionID   string `json:"sessionId"`
}

// cleanTitle is a name on one line, at most maxTitleRunes long.
func cleanTitle(t string) string {
	t = strings.Join(strings.Fields(t), " ")
	if r := []rune(t); len(r) > maxTitleRunes {
		t = string(r[:maxTitleRunes])
	}
	return t
}

// handleRename names a conversation: {sid, title}.
func (a *Agents) handleRename(s *Session, c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Title string }](raw)
	if err != nil {
		return nil, err
	}
	t := cleanTitle(p.Title)
	if t == "" {
		return nil, errors.New("a conversation needs a name")
	}
	s.mu.Lock()
	s.title, s.named, s.titleUnsaved = t, true, true
	s.mu.Unlock()
	s.saveTitle()
	a.broadcastStatus(s)
	return s.Info(), nil
}

// saveTitle appends the name to the session file, once Claude Code has made
// that file and while no turn is writing to it; otherwise it waits (see the
// "result" handling, which calls it again).
func (s *Session) saveTitle() {
	s.mu.Lock()
	id, t, ready := s.claudeID, s.title, s.titleUnsaved && !s.busy
	s.mu.Unlock()
	if !ready || id == "" {
		return
	}
	path := s.a.sessionFile(id)
	if path == "" {
		return // no file before the first message
	}
	if err := appendTitle(path, id, t); err != nil {
		log.Printf("conversation name (session %s): %v", s.ID, err)
		return
	}
	s.mu.Lock()
	if s.title == t { // not renamed again meanwhile
		s.titleUnsaved = false
	}
	s.mu.Unlock()
}

func appendTitle(path, id, title string) error {
	b, err := json.Marshal(customTitleLine{Type: "custom-title", CustomTitle: title, SessionID: id})
	if err != nil {
		return err
	}
	// append only, never create: the file is Claude Code's
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_APPEND, 0)
	if err != nil {
		return err
	}
	_, werr := f.Write(append(b, '\n'))
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	return werr
}

// sessionFile is where Claude Code keeps session `id` for this folder ("" if nowhere yet).
func (a *Agents) sessionFile(id string) string {
	if id == "" || strings.ContainsAny(id, `/\.`) {
		return ""
	}
	for _, dir := range a.projectDirs() {
		p := filepath.Join(dir, id+".jsonl")
		if _, err := os.Stat(p); err == nil {
			return p
		}
	}
	return ""
}

// customTitleIn is the newest name in a session file's lines ("" for none).
func customTitleIn(line []byte, last string) string {
	if !bytes.Contains(line, []byte(`"custom-title"`)) {
		return last
	}
	var e customTitleLine
	if json.Unmarshal(line, &e) != nil || e.Type != "custom-title" {
		return last
	}
	if t := cleanTitle(e.CustomTitle); t != "" {
		return t
	}
	return last
}

// lastCustomTitle reads a session file (its first maxTitleScan bytes) for its newest name.
func lastCustomTitle(path string) string {
	f, err := os.Open(path)
	if err != nil {
		return ""
	}
	defer f.Close()
	sc := bufio.NewScanner(io.LimitReader(f, maxTitleScan))
	sc.Buffer(make([]byte, 0, 64<<10), maxLineBytes)
	last := ""
	for sc.Scan() {
		last = customTitleIn(sc.Bytes(), last)
	}
	// a line past maxLineBytes stops the scan: the name so far still counts
	return last
}

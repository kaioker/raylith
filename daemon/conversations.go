package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

// Conversations Codex took part in, kept so they open again once closed. One with
// Claude alone is in Claude Code's own session file (sessions.go). What Codex keeps is
// its own affair, and neither knows what the other said, so raylithd writes these down
// itself, from the first message on, in conversations/ beside -state:
//
//	<id>.jsonl   what was said and done, an event per line, as the window was told it
//	<id>.json    its name, who talks, and each agent's own id for it (keptAbout)
//
// That folder is this account's alone (ownfolder.go). The project's wouldn't do: its
// owner could change what an agent is told was said.

const (
	convMax   = 8 << 20 // a conversation past this loses its oldest part
	convKeep  = 6 << 20
	convTotal = 50 << 20            // a project's conversations together; the oldest go first
	convAge   = 90 * 24 * time.Hour // and ones nobody went on with for this long
	convEvery = 6 * time.Hour
)

// keptAbout is what's known of a conversation besides what was said. Its permission
// mode isn't: going on with one never allows more than you pick then.
type keptAbout struct {
	Title       string         `json:"title"`
	Named       bool           `json:"named,omitempty"`
	Agent       string         `json:"agent,omitempty"` // who talks now
	Switched    bool           `json:"switched,omitempty"`
	ClaudeID    string         `json:"claudeId,omitempty"`
	Thread      string         `json:"thread,omitempty"` // Codex's id for it
	ClaudeModel string         `json:"claudeModel,omitempty"`
	CodexModel  string         `json:"codexModel,omitempty"`
	CaughtUp    map[string]int `json:"caughtUp,omitempty"` // in lines of the .jsonl
	HandoffDue  bool           `json:"handoffDue,omitempty"`
	Cut         bool           `json:"cut,omitempty"` // its oldest part is gone
	Updated     int64          `json:"updated"`
}

// record is where a session is being written down (guarded by Agents.hmu).
type record struct {
	id     string
	path   string // without .json or .jsonl
	first  int    // the history event its first line is, counted as Session.histBase does
	size   int64
	about  []byte // as last written
	failed bool   // said so in the log; tried again with the next message
}

func (a *Agents) convDir() string { return filepath.Join(a.srv.own, "conversations") }

// keepEvent writes down an event just added to the history. A conversation's record
// starts with the first message after Codex joined, with all that came before.
func (a *Agents) keepEvent(s *Session, ev event) {
	yours := ev.Event == "agent.user"
	if s.rec == nil {
		if !yours || a.srv.own == "" || !s.beKept() {
			return
		}
		s.rec = &record{id: s.ID, path: filepath.Join(a.convDir(), s.ID)}
		s.rec.failing(s.rec.writeAll(s.history, s.histBase))
		return
	}
	if s.rec.failed && !yours {
		return
	}
	err := errors.New("starting over")
	if !s.rec.failed && s.rec.size <= convMax {
		err = s.rec.append(ev)
	}
	if err != nil { // too long, removed meanwhile, or cut short by a full disk
		err = s.rec.writeAll(s.history, s.histBase)
	}
	s.rec.failing(err)
}

// beKept names the session's record, if it has talked to Codex.
func (s *Session) beKept() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.codex == nil {
		return false
	}
	s.keptID = s.ID
	return true
}

// failing notes whether writing works, and says so once when it stops. The
// conversation itself goes on either way.
func (r *record) failing(err error) {
	if err != nil && !r.failed {
		log.Printf("conversation %s isn't being kept: %v", r.id, err)
	}
	r.failed = err != nil
}

func (r *record) append(ev event) error {
	line, err := json.Marshal(ev)
	if err != nil {
		return err
	}
	f, err := os.OpenFile(r.path+".jsonl", os.O_WRONLY|os.O_APPEND, 0) // never made anew here
	if err != nil {
		return err
	}
	n, err := f.Write(append(line, '\n'))
	r.size += int64(n)
	return errors.Join(err, f.Close())
}

// writeAll writes the history anew, its latest convKeep bytes; base is the place of
// its first event.
func (r *record) writeAll(history []event, base int) error {
	lines := make([][]byte, 0, len(history))
	size := 0
	for i := len(history) - 1; i >= 0; i-- {
		line, err := json.Marshal(history[i])
		if err != nil {
			return err
		}
		if size += len(line) + 1; size > convKeep && len(lines) > 0 {
			break
		}
		lines = append(lines, line)
	}
	var b bytes.Buffer
	for i := len(lines) - 1; i >= 0; i-- {
		b.Write(lines[i])
		b.WriteByte('\n')
	}
	if err := os.MkdirAll(filepath.Dir(r.path), 0o700); err != nil {
		return err
	}
	if err := replaceFile(r.path+".jsonl", b.Bytes()); err != nil {
		return err
	}
	r.first, r.size = base+len(history)-len(lines), int64(b.Len())
	r.about = nil // it counts in lines: written again with the next status
	return nil
}

// replaceFile puts a private file in path's place, whole or not at all.
func replaceFile(path string, b []byte) error {
	tmp := path + ".tmp"
	err := os.WriteFile(tmp, b, 0o600)
	if err == nil {
		err = os.Rename(tmp, path)
	}
	if err != nil {
		os.Remove(tmp)
	}
	return err
}

// keepAbout writes down what else is known, when that changed (Agents.hmu held).
func (s *Session) keepAbout() {
	if s.rec == nil || s.rec.failed {
		return
	}
	b, err := json.Marshal(s.aboutNow())
	if err != nil || bytes.Equal(b, s.rec.about) {
		return
	}
	if err := replaceFile(s.rec.path+".json", b); err != nil {
		s.rec.failing(err)
		return
	}
	s.rec.about = b
}

func (s *Session) aboutNow() keptAbout {
	s.mu.Lock()
	defer s.mu.Unlock()
	k := keptAbout{
		Title: s.title, Named: s.named, Agent: s.agentKey(), Switched: s.switched,
		ClaudeID: s.claudeID, Thread: s.codex.thread,
		ClaudeModel: s.claudeKept.model, CodexModel: s.codex.wantModel,
		CaughtUp: map[string]int{}, HandoffDue: s.handoffDue, Cut: s.truncated || s.rec.first > 0, Updated: s.updated.UnixMilli(),
	}
	if k.Agent == "" {
		k.ClaudeModel = s.model
	} else if s.model != "" {
		k.CodexModel = s.model
	}
	for agent, at := range s.caughtUp {
		k.CaughtUp[agent] = max(at-s.rec.first, 0)
	}
	return k
}

// ---- opening them again ---------------------------------------------------

type keptConv struct {
	id    string
	about keptAbout
	size  int64
	at    time.Time
}

// keptConvs lists the conversations written down for this project.
func keptConvs(dir string) []keptConv {
	entries, err := os.ReadDir(dir)
	if err != nil {
		if !os.IsNotExist(err) {
			log.Printf("conversations: %v", err)
		}
		return nil
	}
	var out []keptConv
	for _, e := range entries {
		id, ok := strings.CutSuffix(e.Name(), ".json")
		if !ok || !e.Type().IsRegular() {
			continue
		}
		k := keptConv{id: id}
		b, err := os.ReadFile(filepath.Join(dir, e.Name()))
		if err != nil || json.Unmarshal(b, &k.about) != nil {
			continue
		}
		said, err := os.Lstat(filepath.Join(dir, id+".jsonl"))
		if err != nil || !said.Mode().IsRegular() {
			continue
		}
		k.size, k.at = said.Size()+int64(len(b)), time.UnixMilli(k.about.Updated)
		out = append(out, k)
	}
	return out
}

// findKept finds the conversation called id, by raylithd or by Claude Code.
func (a *Agents) findKept(id string) *keptConv {
	all := keptConvs(a.convDir())
	for i := range all {
		if all[i].id == id || all[i].about.ClaudeID == id {
			return &all[i]
		}
	}
	return nil
}

// resumeKept opens one again, with its history. Each agent goes on with its own side
// of it when it next talks.
func (a *Agents) resumeKept(k *keptConv, mode string) (*Session, error) {
	path := filepath.Join(a.convDir(), k.id)
	b, err := os.ReadFile(path + ".jsonl")
	if err != nil {
		return nil, fmt.Errorf("opening that conversation: %w", err)
	}
	model := k.about.ClaudeModel
	if k.about.Agent == agentCodex {
		model = k.about.CodexModel
	}
	s := a.make(k.about.Agent, k.about.ClaudeID, mode, model)
	history, damaged := readEvents(b, s.ID)
	rec := &record{id: k.id, path: path, size: int64(len(b))}
	if damaged {
		rec.failing(rec.writeAll(history, 0))
	}
	s.restore(k.about, a.sessionFile(k.about.ClaudeID) != "")
	for _, ev := range history {
		if u, ok := ev.Data.(*UserMsg); ok {
			s.userCount = max(s.userCount, u.N)
		}
	}
	if drop := len(history) - maxHistory; drop > 0 {
		history, s.histBase = history[drop:], drop
	}
	s.history, s.rec, s.keptID, s.truncated = history, rec, k.id, k.about.Cut || s.histBase > 0
	a.add(s)
	for _, id := range unanswered(history) { // it ended before you answered
		a.emit(s, "agent.permission.resolved", map[string]any{"sid": s.ID, "requestId": id, "allow": false, "message": "the conversation was closed"}, true)
	}
	a.broadcastStatus(s)
	return s, nil
}

// restore takes what was written down about a conversation, before anyone else has it.
func (s *Session) restore(k keptAbout, claudeHasIt bool) {
	s.title, s.named, s.switched, s.handoffDue = k.Title, k.Named, k.Switched, k.HandoffDue
	s.updated = time.UnixMilli(k.Updated)
	for agent, at := range k.CaughtUp {
		s.caughtUp[agent] = max(at, 0)
	}
	if s.codex == nil {
		s.codex = &codexState{perms: map[string]codexPerm{}, wantModel: k.CodexModel}
	}
	s.codex.thread, s.claudeKept.model = k.Thread, k.ClaudeModel
	if k.ClaudeID != "" && !claudeHasIt { // Claude Code removes old ones: it's told it all again
		s.claudeID, s.caughtUp[""] = "", 0
		s.handoffDue = s.handoffDue || k.Agent == ""
	}
}

// readEvents reads a record's lines, as events of session sid. damaged: a line was cut
// short, as when the server went down.
func readEvents(b []byte, sid string) (events []event, damaged bool) {
	damaged = len(b) > 0 && b[len(b)-1] != '\n'
	for _, line := range bytes.Split(b, []byte("\n")) {
		if len(line) == 0 {
			continue
		}
		ev, err := readEvent(line, sid)
		if err != nil {
			damaged = true
			continue
		}
		events = append(events, ev)
	}
	return events, damaged
}

func readEvent(line []byte, sid string) (event, error) {
	var e struct {
		Event string          `json:"event"`
		Data  json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(line, &e); err != nil {
		return event{}, err
	}
	if e.Event == "agent.user" {
		u := &UserMsg{}
		err := json.Unmarshal(e.Data, u)
		u.Sid = sid
		return event{Event: e.Event, Data: u}, err
	}
	var d map[string]json.RawMessage
	if err := json.Unmarshal(e.Data, &d); err != nil {
		return event{}, err
	}
	data := make(map[string]any, len(d))
	for k, v := range d {
		data[k] = v
	}
	data["sid"] = sid
	return event{Event: e.Event, Data: data}, nil
}

// unanswered lists the permission requests in events that got no answer.
func unanswered(events []event) []string {
	var asked []string
	answered := map[string]bool{}
	for _, ev := range events {
		d, ok := ev.Data.(map[string]any)
		if !ok {
			continue
		}
		var id string
		if raw, ok := d["requestId"].(json.RawMessage); ok && json.Unmarshal(raw, &id) == nil {
			answered[id] = true
			continue
		}
		var m struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
		}
		if raw, ok := d["m"].(json.RawMessage); ok && json.Unmarshal(raw, &m) == nil && m.Type == "control_request" {
			// an id can come back in a later process: only its last asking counts
			asked, answered[m.RequestID] = append(asked, m.RequestID), false
		}
	}
	var out []string
	for _, id := range asked {
		if !answered[id] {
			out, answered[id] = append(out, id), true
		}
	}
	return out
}

// ---- keeping them few ------------------------------------------------------

// tidyConvs removes the old ones now, and then every few hours.
func (a *Agents) tidyConvs() {
	for now := time.Now(); ; now = <-time.After(convEvery) {
		a.openMu.Lock() // none is being opened meanwhile
		dropOldConvs(a.convDir(), a.recording(), now)
		a.openMu.Unlock()
	}
}

// recording is which conversations are open, by their record's id.
func (a *Agents) recording() map[string]bool {
	a.hmu.Lock()
	defer a.hmu.Unlock()
	open := map[string]bool{}
	for _, s := range a.all() {
		if s.rec != nil {
			open[s.rec.id] = true
		}
	}
	return open
}

// dropOldConvs removes from dir what's over the limits, but never one that's open, and
// what was left half written.
func dropOldConvs(dir string, open map[string]bool, now time.Time) {
	if st, err := os.Lstat(dir); err != nil || !st.IsDir() {
		return // most often: Codex was never talked to here
	}
	all := keptConvs(dir)
	sort.Slice(all, func(i, j int) bool { return all[i].at.After(all[j].at) })
	known, total, gone := map[string]bool{}, int64(0), 0
	for _, k := range all {
		known[k.id] = true
		if total += k.size; open[k.id] || total <= convTotal && now.Sub(k.at) <= convAge {
			continue
		}
		total -= k.size
		err := errors.Join(os.Remove(filepath.Join(dir, k.id+".json")), os.Remove(filepath.Join(dir, k.id+".jsonl")))
		if err != nil {
			log.Printf("conversations: %v", err)
			continue
		}
		gone++
	}
	if gone > 0 {
		log.Printf("conversations: removed %d old ones", gone)
	}
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		id, _, _ := strings.Cut(e.Name(), ".")
		if st, err := e.Info(); err == nil && !known[id] && !open[id] && isHalf(e.Name(), st) && now.Sub(st.ModTime()) > 24*time.Hour {
			os.Remove(filepath.Join(dir, e.Name()))
		}
	}
}

func isHalf(name string, st fs.FileInfo) bool {
	return st.Mode().IsRegular() && (strings.HasSuffix(name, ".jsonl") || strings.HasSuffix(name, ".tmp"))
}

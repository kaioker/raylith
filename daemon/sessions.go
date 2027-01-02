package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

// ---- rewind -------------------------------------------------------------

// handleRewind goes back to just before one of your messages: the files
// (Claude Code's own checkpoints) and/or the conversation (resuming the
// session up to the assistant message before it, as a fork).
func (a *Agents) handleRewind(s *Session, c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		UUID         string `json:"uuid"`
		Files        bool   `json:"files"`
		Conversation bool   `json:"conversation"`
		DryRun       bool   `json:"dryRun"`
	}](raw)
	if err != nil {
		return nil, err
	}
	s.mu.Lock()
	switched := s.switched
	s.mu.Unlock()
	if s.isCodex() || switched {
		return nil, errors.New("a conversation that has talked to Codex can't be rewound")
	}
	if p.UUID == "" {
		return nil, errors.New("that message has no checkpoint yet")
	}
	a.hmu.Lock()
	var target *UserMsg
	cut := -1
	for i, ev := range s.history {
		if u, ok := ev.Data.(*UserMsg); ok && ev.Event == "agent.user" && u.UUID == p.UUID {
			target, cut = u, i
			break
		}
	}
	a.hmu.Unlock()
	if target == nil {
		return nil, errors.New("that message isn't in this conversation any more")
	}
	if s.Info().Busy && !p.DryRun {
		return nil, errors.New("Claude is working: stop it first")
	}

	out := map[string]any{"text": target.Text}
	if p.Files || p.DryRun {
		if err := s.ensureRunning(); err != nil {
			return nil, err
		}
		res, err := s.control(map[string]any{"subtype": "rewind_files", "user_message_id": p.UUID, "dry_run": p.DryRun || !p.Files}, 30*time.Second)
		if err != nil {
			if p.Files && !p.DryRun {
				return nil, err
			}
			out["filesError"] = err.Error()
		} else {
			out["files"] = res
		}
	}
	if p.DryRun || !p.Conversation {
		return out, nil
	}

	s.Stop()
	s.mu.Lock()
	if target.ForkAt == "" {
		s.claudeID = "" // rewinding to before the first message: a fresh conversation
	}
	s.resumeAt = target.ForkAt
	s.lastAsst = target.ForkAt
	s.context = nil
	s.mu.Unlock()
	a.hmu.Lock()
	s.history = s.history[:cut]
	empty := true
	for _, ev := range s.history {
		if ev.Event == "agent.user" {
			empty = false
			break
		}
	}
	a.srv.broadcastAgent(event{Event: "agent.reload", Data: map[string]string{"sid": s.ID}}, s.ID)
	a.hmu.Unlock()
	if empty {
		s.mu.Lock()
		if !s.named {
			s.title = ""
		}
		s.mu.Unlock()
	}
	a.broadcastStatus(s)
	return out, nil
}

// ---- past conversations (Claude Code's own session files) ---------------

var slugRe = regexp.MustCompile(`[^a-zA-Z0-9]`)

// projectDirs lists where Claude Code keeps this folder's sessions.
func (a *Agents) projectDirs() []string {
	base := os.Getenv("CLAUDE_CONFIG_DIR")
	if base == "" {
		home, _ := os.UserHomeDir()
		base = filepath.Join(home, ".claude")
	}
	roots := []string{a.srv.root}
	if real, err := filepath.EvalSymlinks(a.srv.root); err == nil && real != a.srv.root {
		roots = append(roots, real)
	}
	var out []string
	for _, r := range roots {
		out = append(out, filepath.Join(base, "projects", slugRe.ReplaceAllString(r, "-")))
	}
	return out
}

type PastSession struct {
	ClaudeID string `json:"claudeId"`        // what opens it again, as in SessionInfo
	Agent    string `json:"agent,omitempty"` // who talked last
	Title    string `json:"title"`
	Updated  int64  `json:"updated"`
	Size     int64  `json:"size"`
}

const maxPast = 40

// handlePast lists the conversations that aren't open, latest first: Claude Code's own,
// and the ones raylithd keeps as Codex took part (which hide Claude's part of them).
func (a *Agents) handlePast(c *Conn, _ json.RawMessage) (any, error) {
	skip := map[string]bool{"": true}
	for _, s := range a.all() {
		s.mu.Lock()
		skip[s.claudeID], skip[s.keptID] = true, true
		s.mu.Unlock()
	}
	out := []PastSession{}
	for _, k := range keptConvs(a.convDir()) {
		if !skip[k.id] {
			title := k.about.Title
			if title == "" {
				title = "(image)"
			}
			out = append(out, PastSession{ClaudeID: k.id, Agent: k.about.Agent, Title: title, Updated: k.about.Updated, Size: k.size})
		}
		skip[k.about.ClaudeID] = true
	}
	out = append(out, a.pastClaude(skip)...)
	sort.SliceStable(out, func(i, j int) bool { return out[i].Updated > out[j].Updated })
	return out[:min(len(out), maxPast)], nil
}

// pastClaude lists the latest of Claude Code's own session files, but those in skip.
func (a *Agents) pastClaude(skip map[string]bool) []PastSession {
	type file struct {
		path string
		info os.FileInfo
	}
	var files []file
	for _, dir := range a.projectDirs() {
		ents, _ := os.ReadDir(dir)
		for _, e := range ents {
			id, ok := strings.CutSuffix(e.Name(), ".jsonl")
			if !ok || e.IsDir() || skip[id] {
				continue
			}
			if info, err := e.Info(); err == nil && info.Size() > 0 {
				skip[id] = true
				files = append(files, file{filepath.Join(dir, e.Name()), info})
			}
		}
	}
	sort.Slice(files, func(i, j int) bool { return files[i].info.ModTime().After(files[j].info.ModTime()) })
	out := []PastSession{}
	for _, f := range files {
		if len(out) >= maxPast {
			break
		}
		title := firstPrompt(f.path)
		if title == "" {
			continue // nothing you typed: e.g. a session that only ran a command
		}
		title = titleFrom(title)
		if named := lastCustomTitle(f.path); named != "" {
			title = named
		}
		out = append(out, PastSession{
			ClaudeID: strings.TrimSuffix(filepath.Base(f.path), ".jsonl"),
			Title:    title, Updated: f.info.ModTime().UnixMilli(), Size: f.info.Size(),
		})
	}
	return out
}

type logEntry struct {
	Type        string          `json:"type"`
	UUID        string          `json:"uuid"`
	ParentUUID  *string         `json:"parentUuid"`
	LogicalUUID *string         `json:"logicalParentUuid"`
	IsSidechain bool            `json:"isSidechain"`
	IsMeta      bool            `json:"isMeta"`
	Message     json.RawMessage `json:"message"`
}

type logMessage struct {
	Role    string          `json:"role"`
	Content json.RawMessage `json:"content"`
}

// promptOf returns what you typed in a user entry (and its images and context
// labels), or ok=false for tool results and Claude Code's own injected text.
func promptOf(e *logEntry) (text string, images []Image, context []string, ok bool) {
	if e.Type != "user" || e.IsMeta || e.IsSidechain {
		return
	}
	var m logMessage
	if json.Unmarshal(e.Message, &m) != nil {
		return
	}
	var str string
	if json.Unmarshal(m.Content, &str) == nil {
		text = str
	} else {
		var blocks []struct {
			Type   string `json:"type"`
			Text   string `json:"text"`
			Source struct {
				MediaType string `json:"media_type"`
				Data      string `json:"data"`
			} `json:"source"`
		}
		if json.Unmarshal(m.Content, &blocks) != nil {
			return
		}
		var parts []string
		for _, b := range blocks {
			switch b.Type {
			case "tool_result":
				return "", nil, nil, false
			case "image":
				images = append(images, Image{MediaType: b.Source.MediaType, Data: b.Source.Data})
			case "text":
				if strings.HasPrefix(b.Text, "<ide_") {
					context = append(context, "editor context")
				} else {
					parts = append(parts, b.Text)
				}
			}
		}
		text = strings.Join(parts, "\n")
	}
	t := strings.TrimSpace(text)
	if t == "" && len(images) == 0 {
		return "", nil, nil, false
	}
	for _, p := range []string{"<command-", "<local-command-", "Caveat: ", "<system-reminder>", "[Request interrupted"} {
		if strings.HasPrefix(t, p) {
			return "", nil, nil, false
		}
	}
	return text, images, context, true
}

func firstPrompt(path string) string {
	f, err := os.Open(path)
	if err != nil {
		return ""
	}
	defer f.Close()
	r := bufio.NewReaderSize(io.LimitReader(f, 2<<20), 1<<20)
	for {
		line, err := r.ReadBytes('\n')
		if bytes.Contains(line, []byte(`"type":"user"`)) {
			var e logEntry
			if json.Unmarshal(line, &e) == nil {
				if t, imgs, _, ok := promptOf(&e); ok {
					if strings.TrimSpace(t) == "" && len(imgs) > 0 {
						return "(image)"
					}
					return t
				}
			}
		}
		if err != nil {
			return ""
		}
	}
}

// handleResumePast opens a past conversation as a live session, with its messages
// shown. The mode and model are `agent`'s, and left out if another one talks in it.
func (a *Agents) handleResumePast(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ClaudeID, Agent, Mode, Model string }](raw)
	if err != nil {
		return nil, err
	}
	s, err := a.resume(p.ClaudeID, agentKept{agent: p.Agent, mode: p.Mode, model: p.Model})
	if err != nil {
		return nil, err
	}
	return s.Info(), nil
}

// resume opens a conversation stored on this host, with its history; its agent
// starts with the next message.
func (a *Agents) resume(claudeID string, with agentKept) (*Session, error) {
	if claudeID == "" || strings.ContainsAny(claudeID, `/\.`) {
		return nil, errors.New("bad session id")
	}
	a.openMu.Lock()
	defer a.openMu.Unlock()
	for _, s := range a.all() {
		s.mu.Lock()
		same := s.claudeID == claudeID || s.keptID == claudeID
		s.mu.Unlock()
		if same {
			return s, nil
		}
	}
	if k := a.findKept(claudeID); k != nil {
		if k.about.Agent != with.agent {
			with.mode = ""
		}
		return a.resumeKept(k, with.mode)
	}
	if with.agent != "" {
		with.mode, with.model = "", ""
	}
	var path string
	for _, dir := range a.projectDirs() {
		if _, err := os.Stat(filepath.Join(dir, claudeID+".jsonl")); err == nil {
			path = filepath.Join(dir, claudeID+".jsonl")
			break
		}
	}
	if path == "" {
		return nil, errors.New("that conversation isn't stored on this host")
	}
	s := a.create("", claudeID, with.mode, with.model)
	history, title, lastAsst, truncated := loadTranscript(path, s.ID)
	named := lastCustomTitle(path)
	s.mu.Lock()
	s.title, s.lastAsst = title, lastAsst
	if named != "" {
		s.title, s.named = named, true
	}
	for _, ev := range history {
		if ev.Event == "agent.user" {
			s.userCount++
		}
	}
	if fi, err := os.Stat(path); err == nil {
		s.updated = fi.ModTime()
	}
	s.mu.Unlock()
	a.hmu.Lock()
	s.history, s.truncated = history, truncated
	a.hmu.Unlock()
	a.broadcastStatus(s)
	return s, nil
}

// loadTranscript turns a Claude Code session file into the events the UI
// renders: the main thread only, following parentUuid back from the newest
// message (so earlier rewinds and side branches are left out).
func loadTranscript(path, sid string) (history []event, title, lastAsst string, truncated bool) {
	data, err := os.ReadFile(path)
	if err != nil {
		return
	}
	byID := map[string]*logEntry{}
	var last *logEntry
	for _, line := range bytes.Split(data, []byte("\n")) {
		if len(bytes.TrimSpace(line)) == 0 {
			continue
		}
		e := &logEntry{}
		if json.Unmarshal(line, e) != nil || e.UUID == "" {
			continue
		}
		byID[e.UUID] = e
		if (e.Type == "user" || e.Type == "assistant") && !e.IsSidechain {
			last = e
		}
	}
	var chain []*logEntry
	for e := last; e != nil; {
		chain = append(chain, e)
		if e.ParentUUID == nil {
			truncated = e.LogicalUUID != nil // compacted: older messages are summarized away
			break
		}
		next := byID[*e.ParentUUID]
		if next == nil {
			truncated = true
			break
		}
		e = next
		if len(chain) > 200000 {
			break
		}
	}
	n := 0
	for i := len(chain) - 1; i >= 0; i-- {
		e := chain[i]
		switch e.Type {
		case "assistant":
			lastAsst = e.UUID
			history = append(history, event{Event: "agent", Data: map[string]any{"sid": sid, "m": map[string]any{
				"type": "assistant", "uuid": e.UUID, "message": lighten(e.Message), "parent_tool_use_id": nil,
			}}})
		case "user":
			if text, images, context, ok := promptOf(e); ok {
				n++
				if title == "" {
					title = titleFrom(text)
				}
				history = append(history, event{Event: "agent.user", Data: &UserMsg{Sid: sid, N: n, Text: text, Images: lightImages(images), Context: context, UUID: e.UUID, ForkAt: lastAsst}})
			} else if !e.IsMeta && !e.IsSidechain {
				history = append(history, event{Event: "agent", Data: map[string]any{"sid": sid, "m": map[string]any{
					"type": "user", "message": lighten(e.Message), "parent_tool_use_id": nil,
				}}})
			}
		}
	}
	if len(history) > maxHistory {
		history, truncated = history[len(history)-maxHistory:], true
	}
	return
}

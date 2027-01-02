package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

// A conversation can switch between Claude and Codex as it goes: one Session,
// one history, and each agent keeps its own conversation (Claude Code's session,
// Codex's thread) to resume when switched back to. The agent switched to is
// told what happened since it last took part, before your next message.

// agentKept is what you picked for an agent, for when it next talks.
type agentKept struct {
	agent, mode, model string
}

// handoffMax caps the story told to an agent taking over; the oldest goes first.
const handoffMax = 48 << 10

// agentName is what the app and the hand-over call an agent.
func agentName(agent string) string {
	if agent == agentCodex {
		return "Codex"
	}
	return "Claude"
}

func (s *Session) agentKey() string {
	if s.isCodex() {
		return agentCodex
	}
	return ""
}

// switchAgent hands the conversation to another agent between turns. model,
// when set, is the one to start on; otherwise the agent's own from before.
func (a *Agents) switchAgent(s *Session, to string, model *string) error {
	if to != "" && to != agentCodex {
		return errors.New("unknown agent " + to)
	}
	from := s.agentKey()
	if to == from {
		return nil
	}
	s.mu.Lock()
	busy := s.busy || len(s.pending) > 0
	s.mu.Unlock()
	if busy {
		return errors.New("wait for this turn to finish, or press Stop, before switching models")
	}
	s.Stop() // between turns: both agents' conversations resume where they were
	a.hmu.Lock()
	end := s.histBase + len(s.history)
	a.hmu.Unlock()
	s.mu.Lock()
	s.caughtUp[from] = end
	if from == agentCodex {
		s.codex.wantMode, s.codex.wantModel = s.mode, s.model
	} else {
		s.claudeKept = agentKept{mode: s.mode, model: s.model}
	}
	if to == agentCodex {
		if s.codex == nil {
			s.codex = &codexState{perms: map[string]codexPerm{}}
		}
		if model != nil {
			s.codex.wantModel = *model
		}
		s.mode, s.model = "", "" // Codex says once it starts
	} else {
		s.mode, s.model = s.claudeKept.mode, s.claudeKept.model
		if s.mode == "" {
			s.mode = a.cfg.Mode
		}
		if model != nil {
			s.model = *model
		}
	}
	s.codexOn.Store(to == agentCodex)
	s.context, s.switched, s.handoffDue = nil, true, true
	s.mu.Unlock()
	s.emitMsg(map[string]any{"type": "system", "subtype": "raylith_note", "agent": agentName(to), "text": "Switched to " + agentName(to) + "."})
	a.broadcastStatus(s)
	return nil
}

// takeHandoff gives what happened since this agent last took part, to send
// before your message, once after a switch; undo puts it back if that fails.
func (s *Session) takeHandoff() (note string, undo func()) {
	s.a.hmu.Lock() // the history's lock, then the session's
	defer s.a.hmu.Unlock()
	s.mu.Lock()
	defer s.mu.Unlock()
	if !s.handoffDue {
		return "", func() {}
	}
	key := s.agentKey()
	end := s.histBase + len(s.history)
	start := min(max(s.caughtUp[key]-s.histBase, 0), len(s.history))
	events := append([]event(nil), s.history[start:]...)
	was := s.caughtUp[key]
	s.handoffDue, s.caughtUp[key] = false, end
	undo = func() {
		s.mu.Lock()
		s.handoffDue, s.caughtUp[key] = true, was
		s.mu.Unlock()
	}
	other := agentName("")
	if key == "" {
		other = agentName(agentCodex)
	}
	return handoffNote(events, other, agentName(key)), undo
}

// retell is the whole story but your latest message, once, for a Codex that lost its
// side of the conversation.
func (s *Session) retell() string {
	s.a.hmu.Lock()
	defer s.a.hmu.Unlock()
	s.mu.Lock()
	forgot := s.codex.forgot
	s.codex.forgot = false
	s.mu.Unlock()
	if !forgot {
		return ""
	}
	last := len(s.history)
	for last > 0 && s.history[last-1].Event != "agent.user" {
		last--
	}
	return handoffNote(s.history[:max(last-1, 0)], agentName(agentCodex), agentName(agentCodex))
}

// handoffNote tells `me` what happened in events, which start with `who` talking.
func handoffNote(events []event, who, me string) string {
	lines := []string{}
	for _, ev := range events {
		var l string
		l, who = transcriptLine(ev, who)
		if l != "" {
			lines = append(lines, l)
		}
	}
	if len(lines) == 0 {
		return ""
	}
	size := len(lines) - 1 // the newlines between
	for _, l := range lines {
		size += len(l)
	}
	first := 0
	for size > handoffMax && first < len(lines)-1 { // the oldest go first
		size -= len(lines[first]) + 1
		first++
	}
	body := strings.Join(lines[first:], "\n")
	if first > 0 {
		body = "(the earliest part is left out)\n" + body
	}
	return fmt.Sprintf("You (%s) are taking over this conversation: the user switched to you in this same folder. "+
		"Here is what happened since you last took part, oldest first, with tool output shortened. "+
		"Carry on from where it left off and don't redo what's done.\n\n<earlier-conversation>\n%s\n</earlier-conversation>", me, body)
}

// transcriptLine turns one history event into a line of the story, and says
// who talks next (a switch or an agent's hello changes it).
func transcriptLine(ev event, who string) (string, string) {
	b, err := json.Marshal(ev.Data)
	if err != nil {
		return "", who
	}
	if ev.Event == "agent.user" {
		var u UserMsg
		if json.Unmarshal(b, &u) != nil || strings.TrimSpace(u.Text) == "" {
			return "", who
		}
		return "User: " + u.Text, who
	}
	var d struct {
		M struct {
			Type    string `json:"type"`
			Subtype string `json:"subtype"`
			Agent   string `json:"agent"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		} `json:"m"`
	}
	if ev.Event != "agent" || json.Unmarshal(b, &d) != nil {
		return "", who
	}
	m := d.M
	switch {
	case m.Type == "system" && m.Agent != "":
		return "", m.Agent
	case m.Type == "system" && m.Subtype == "init":
		return "", "Claude" // Claude's hello names no agent
	case m.Type == "assistant" || m.Type == "user":
		return contentLines(m.Message.Content, who), who
	}
	return "", who
}

// contentLines tells a message's text, tool calls and their results.
func contentLines(raw json.RawMessage, who string) string {
	var blocks []struct {
		Type    string          `json:"type"`
		Text    string          `json:"text"`
		Name    string          `json:"name"`
		Input   json.RawMessage `json:"input"`
		Content json.RawMessage `json:"content"`
		IsError bool            `json:"is_error"`
	}
	if json.Unmarshal(raw, &blocks) != nil {
		return "" // a plain string is a message you sent, told already
	}
	out := []string{}
	for _, b := range blocks {
		switch b.Type {
		case "text":
			if t := strings.TrimSpace(b.Text); t != "" {
				out = append(out, who+": "+t)
			}
		case "tool_use":
			out = append(out, fmt.Sprintf("%s used %s: %s", who, b.Name, shorten(toolGist(b.Input), 300)))
		case "tool_result":
			label := "Result"
			if b.IsError {
				label = "Error"
			}
			if t := strings.TrimSpace(resultText(b.Content)); t != "" {
				out = append(out, "  "+label+": "+shorten(t, 400))
			}
		}
	}
	return strings.Join(out, "\n")
}

// toolGist is the part of a tool's input that says what it did.
func toolGist(raw json.RawMessage) string {
	var in map[string]any
	if json.Unmarshal(raw, &in) != nil {
		return string(raw)
	}
	for _, k := range []string{"command", "file_path", "path", "pattern", "url", "query"} {
		if v, ok := in[k].(string); ok && v != "" {
			return v
		}
	}
	return string(raw)
}

// resultText reads a tool result's content: a string, or text blocks.
func resultText(raw json.RawMessage) string {
	var s string
	if json.Unmarshal(raw, &s) == nil {
		return s
	}
	var blocks []struct {
		Text string `json:"text"`
	}
	json.Unmarshal(raw, &blocks)
	parts := make([]string, 0, len(blocks))
	for _, b := range blocks {
		parts = append(parts, b.Text)
	}
	return strings.Join(parts, "\n")
}

func shorten(s string, n int) string {
	s = strings.TrimSpace(s)
	if r := []rune(s); len(r) > n {
		return string(r[:n]) + "…"
	}
	return s
}

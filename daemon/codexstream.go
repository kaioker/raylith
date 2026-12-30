package main

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
)

// Codex speaks the Agent Client Protocol; the app draws Claude Code's
// stream-json. codexStream turns one into the other, so a Codex conversation
// looks and replays like a Claude one: live text and thinking as stream
// events, then each finished block, tool use and tool result as a message.
//
// A codexStream belongs to its connection's handling goroutine (acp.go):
// nothing else touches it.

type codexStream struct {
	text     strings.Builder
	thought  strings.Builder
	thinking bool
	tools    map[string]*codexTool
	plans    int
}

func newCodexStream() *codexStream {
	return &codexStream{tools: map[string]*codexTool{}}
}

func (s *Session) emitMsg(m map[string]any) {
	b, err := json.Marshal(m)
	if err != nil {
		return
	}
	s.a.emit(s, "agent", map[string]any{"sid": s.ID, "m": lighten(b)}, m["type"] != "stream_event")
	kind, _ := m["type"].(string)
	s.a.srv.activity.agentDid(&s.deeds, "Codex", kind, b)
}

func assistant(block map[string]any) map[string]any {
	return map[string]any{"type": "assistant", "message": map[string]any{"role": "assistant", "content": []any{block}}}
}

func delta(kind, key, text string) map[string]any {
	return map[string]any{"type": "stream_event", "event": map[string]any{"type": "content_block_delta", "delta": map[string]any{"type": kind, key: text}}}
}

// say adds to what the agent is saying.
func (st *codexStream) say(s *Session, text string) {
	if st.thinking {
		st.endThought(s)
	}
	st.text.WriteString(text)
	s.emitMsg(delta("text_delta", "text", text))
}

// think adds to what the agent is thinking.
func (st *codexStream) think(s *Session, text string) {
	if st.text.Len() > 0 {
		st.endText(s)
	}
	if !st.thinking {
		st.thinking = true
		s.emitMsg(map[string]any{"type": "stream_event", "event": map[string]any{"type": "content_block_start", "content_block": map[string]any{"type": "thinking"}}})
	}
	st.thought.WriteString(text)
	s.emitMsg(delta("thinking_delta", "thinking", text))
}

func (st *codexStream) endText(s *Session) {
	if t := st.text.String(); strings.TrimSpace(t) != "" {
		s.emitMsg(assistant(map[string]any{"type": "text", "text": t}))
	}
	st.text.Reset()
}

func (st *codexStream) endThought(s *Session) {
	s.emitMsg(map[string]any{"type": "stream_event", "event": map[string]any{"type": "content_block_stop"}})
	s.emitMsg(assistant(map[string]any{"type": "thinking", "thinking": st.thought.String()}))
	st.thought.Reset()
	st.thinking = false
}

// flush finishes whatever block is open.
func (st *codexStream) flush(s *Session) {
	if st.thinking {
		st.endThought(s)
	}
	if st.text.Len() > 0 {
		st.endText(s)
	}
}

// tool takes a tool_call or tool_call_update (or a permission request's
// toolCall) and shows the tool as it now stands.
func (st *codexStream) tool(s *Session, raw json.RawMessage) *codexTool {
	st.flush(s)
	var head struct {
		ToolCallID string `json:"toolCallId"`
	}
	json.Unmarshal(raw, &head)
	t := st.tools[head.ToolCallID]
	if t == nil {
		t = &codexTool{ID: head.ToolCallID}
		st.tools[head.ToolCallID] = t
	}
	t.merge(raw)
	st.show(s, t)
	return t
}

func (st *codexStream) show(s *Session, t *codexTool) {
	name, input := t.render()
	key, _ := json.Marshal([]any{name, input})
	if string(key) != t.shown { // the app replaces a tool shown again under the same id
		t.shown = string(key)
		s.emitMsg(assistant(map[string]any{"type": "tool_use", "id": t.ID, "name": name, "input": input}))
	}
	if !t.done && (t.Status == "completed" || t.Status == "failed") {
		t.done = true
		s.emitMsg(map[string]any{"type": "user", "message": map[string]any{"role": "user", "content": []any{
			map[string]any{"type": "tool_result", "tool_use_id": t.ID, "content": t.output(), "is_error": t.Status == "failed"},
		}}})
	}
}

// plan shows the agent's plan as Claude's to-do list.
func (st *codexStream) plan(s *Session, raw json.RawMessage) {
	st.flush(s)
	var p struct {
		Entries []struct {
			Content string `json:"content"`
			Status  string `json:"status"`
		} `json:"entries"`
	}
	if json.Unmarshal(raw, &p) != nil {
		return
	}
	todos := make([]map[string]any, 0, len(p.Entries))
	for _, e := range p.Entries {
		todos = append(todos, map[string]any{"content": e.Content, "status": e.Status, "activeForm": e.Content})
	}
	st.plans++
	id := fmt.Sprintf("plan-%d", st.plans)
	s.emitMsg(assistant(map[string]any{"type": "tool_use", "id": id, "name": "TodoWrite", "input": map[string]any{"todos": todos}}))
	s.emitMsg(map[string]any{"type": "user", "message": map[string]any{"role": "user", "content": []any{
		map[string]any{"type": "tool_result", "tool_use_id": id, "content": ""},
	}}})
}

// endTurn closes the turn's blocks and forgets its tools.
func (st *codexStream) endTurn(s *Session) {
	st.flush(s)
	st.tools = map[string]*codexTool{}
}

// ---- tools ----------------------------------------------------------------

type codexTool struct {
	ID        string
	Title     string
	Kind      string
	Status    string
	Content   []json.RawMessage
	Locations []struct {
		Path string `json:"path"`
	}
	RawInput  json.RawMessage
	RawOutput json.RawMessage
	term      strings.Builder // a command's output, as it streamed
	exitCode  *int

	shown string // what was last shown, to show it again only when it changes
	done  bool   // its result was shown
}

// merge takes the fields an update carries; the rest stay as they were.
func (t *codexTool) merge(raw json.RawMessage) {
	var u struct {
		Title     *string           `json:"title"`
		Kind      *string           `json:"kind"`
		Status    *string           `json:"status"`
		Content   []json.RawMessage `json:"content"`
		Locations []struct {
			Path string `json:"path"`
		} `json:"locations"`
		RawInput  json.RawMessage `json:"rawInput"`
		RawOutput json.RawMessage `json:"rawOutput"`
		Meta      struct {
			Output *struct {
				Data string `json:"data"`
			} `json:"terminal_output_delta"`
			Exit *struct {
				Code *int `json:"exit_code"`
			} `json:"terminal_exit"`
		} `json:"_meta"`
	}
	if json.Unmarshal(raw, &u) != nil {
		return
	}
	// codex-acp streams a command's output beside the update, not in it
	if o := u.Meta.Output; o != nil && t.term.Len() < maxTermOutput {
		t.term.WriteString(o.Data)
	}
	if e := u.Meta.Exit; e != nil {
		t.exitCode = e.Code
	}
	if u.Title != nil {
		t.Title = *u.Title
	}
	if u.Kind != nil {
		t.Kind = *u.Kind
	}
	if u.Status != nil {
		t.Status = *u.Status
	}
	if u.Content != nil {
		t.Content = u.Content
	}
	if u.Locations != nil {
		t.Locations = u.Locations
	}
	if len(u.RawInput) > 0 && string(u.RawInput) != "null" {
		t.RawInput = u.RawInput
	}
	if len(u.RawOutput) > 0 && string(u.RawOutput) != "null" {
		t.RawOutput = u.RawOutput
	}
}

// maxTermOutput is how much of a command's output a tool keeps; the app shows less.
const maxTermOutput = 64 << 10

type codexDiff struct {
	Type    string  `json:"type"`
	Path    string  `json:"path"`
	OldText *string `json:"oldText"`
	NewText string  `json:"newText"`
}

func (t *codexTool) diff() *codexDiff {
	for _, c := range t.Content {
		var d codexDiff
		if json.Unmarshal(c, &d) == nil && d.Type == "diff" {
			return &d
		}
	}
	return nil
}

// render names the tool and its input the way Claude Code would, so the app
// shows edits as diffs, commands as commands and files as files.
func (t *codexTool) render() (string, map[string]any) {
	if d := t.diff(); d != nil {
		if d.OldText == nil {
			return "Write", map[string]any{"file_path": d.Path, "content": d.NewText}
		}
		return "Edit", map[string]any{"file_path": d.Path, "old_string": *d.OldText, "new_string": d.NewText}
	}
	switch t.Kind {
	case "execute":
		return "Bash", map[string]any{"command": t.command(), "description": t.Title}
	case "read":
		return "Read", map[string]any{"file_path": t.path()}
	case "search":
		return "Grep", map[string]any{"pattern": t.Title}
	case "fetch":
		return "WebFetch", map[string]any{"url": t.Title}
	case "edit", "delete", "move":
		return strings.ToUpper(t.Kind[:1]) + t.Kind[1:], map[string]any{"file_path": t.path(), "description": t.Title}
	case "think":
		return "Think", map[string]any{"description": t.Title}
	}
	return "Tool", map[string]any{"description": t.Title}
}

// command is the shell command a tool runs, without the `bash -lc` around it.
func (t *codexTool) command() string {
	var in map[string]json.RawMessage
	json.Unmarshal(t.RawInput, &in)
	for _, k := range []string{"command", "cmd"} {
		var s string
		if json.Unmarshal(in[k], &s) == nil && s != "" {
			return unwrapShellString(s)
		}
		var argv []string
		if json.Unmarshal(in[k], &argv) == nil && len(argv) > 0 {
			return unwrapShell(argv)
		}
	}
	return t.Title
}

func unwrapShell(argv []string) string {
	if len(argv) == 3 && (argv[1] == "-lc" || argv[1] == "-c") {
		switch filepath.Base(argv[0]) {
		case "bash", "sh", "zsh":
			return argv[2]
		}
	}
	return strings.Join(argv, " ")
}

// unwrapShellString takes the command out of `/bin/zsh -lc "…"`, as Codex
// sends it, or gives back the line as it is.
func unwrapShellString(cmd string) string {
	for _, sh := range []string{"bash", "zsh", "sh"} {
		for _, flag := range []string{" -lc ", " -c "} {
			i := strings.Index(cmd, sh+flag)
			if i < 0 || (i > 0 && cmd[i-1] != '/') || strings.ContainsAny(cmd[:i], " \t\n") {
				continue // not the start of the line, or only part of a word
			}
			if inner, ok := unquoteShell(cmd[i+len(sh)+len(flag):]); ok {
				return inner
			}
		}
	}
	return cmd
}

// unquoteShell reads s as a shell word, such as "a"'b'"c" (quotes switch
// inside one word); false if s is more than one word or isn't closed.
func unquoteShell(s string) (string, bool) {
	var b strings.Builder
	quote := byte(0) // the quote we're inside, if any
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case quote == '\'':
			if c == '\'' {
				quote = 0
				continue
			}
		case quote == '"':
			if c == '"' {
				quote = 0
				continue
			}
			if c == '\\' && i+1 < len(s) && strings.IndexByte("\"\\$`", s[i+1]) >= 0 {
				i++
				c = s[i]
			}
		case c == '\'' || c == '"':
			quote = c
			continue
		case c == '\\' && i+1 < len(s):
			i++
			c = s[i]
		case c == ' ' || c == '\t' || c == '\n':
			return "", false // a second word
		}
		b.WriteByte(c)
	}
	return b.String(), quote == 0
}

func (t *codexTool) path() string {
	if len(t.Locations) > 0 && t.Locations[0].Path != "" {
		return t.Locations[0].Path
	}
	var in map[string]json.RawMessage
	json.Unmarshal(t.RawInput, &in)
	for _, k := range []string{"path", "file_path"} {
		var s string
		if json.Unmarshal(in[k], &s) == nil && s != "" {
			return s
		}
	}
	return t.Title
}

// output is what the tool gave back, as text.
func (t *codexTool) output() string {
	var parts []string
	for _, c := range t.Content {
		var item struct {
			Type    string `json:"type"`
			Content struct {
				Type string `json:"type"`
				Text string `json:"text"`
			} `json:"content"`
		}
		if json.Unmarshal(c, &item) == nil && item.Type == "content" && item.Content.Type == "text" {
			parts = append(parts, item.Content.Text)
		}
	}
	if len(parts) > 0 {
		return strings.Join(parts, "\n")
	}
	if t.term.Len() > 0 || t.exitCode != nil {
		out := t.term.String()
		if t.exitCode != nil && *t.exitCode != 0 {
			out += fmt.Sprintf("\n(exit code %d)", *t.exitCode)
		}
		return strings.TrimLeft(out, "\n")
	}
	var out map[string]json.RawMessage
	if json.Unmarshal(t.RawOutput, &out) == nil {
		for _, k := range []string{"formatted_output", "aggregated_output", "stdout", "output"} {
			var s string
			if json.Unmarshal(out[k], &s) == nil && s != "" {
				return s
			}
		}
	}
	if s := string(t.RawOutput); s != "" && s != "{}" {
		return s
	}
	return ""
}

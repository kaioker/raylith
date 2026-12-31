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
	rows := t.rows()
	for i, r := range rows {
		key, _ := json.Marshal(r)
		if i < len(t.shown) && string(key) == t.shown[i] {
			continue
		}
		// the app replaces a tool shown again under the same id
		s.emitMsg(assistant(map[string]any{"type": "tool_use", "id": t.rowID(i), "name": r.Name, "input": r.Input}))
		if i < len(t.shown) {
			t.shown[i] = string(key)
		} else {
			t.shown = append(t.shown, string(key))
		}
	}
	if t.done || t.Status != "completed" && t.Status != "failed" {
		return
	}
	t.done = true
	for i := range t.shown {
		s.emitMsg(map[string]any{"type": "user", "message": map[string]any{"role": "user", "content": []any{
			map[string]any{"type": "tool_result", "tool_use_id": t.rowID(i), "content": t.output(), "is_error": t.Status == "failed"},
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

	shown []string // its rows as last shown, to show one again only when it changes
	done  bool     // its result was shown
}

// toolRow is a tool as Claude Code would have it. A patch is one tool to Codex, and here
// a row for each of its files.
type toolRow struct {
	Name  string
	Input map[string]any
}

// rowID names a row: the first has the tool's own id.
func (t *codexTool) rowID(i int) string {
	if i == 0 {
		return t.ID
	}
	return fmt.Sprintf("%s#%d", t.ID, i+1)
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
	Meta    struct {
		Kind string `json:"kind"` // add, delete or update
	} `json:"_meta"`
}

// edits are the files a patch changes, in its order. Codex sends each changed part of a
// file as a diff of its own.
func (t *codexTool) edits() []toolRow {
	var paths []string
	parts := map[string][]codexDiff{}
	for _, c := range t.Content {
		var d codexDiff
		if json.Unmarshal(c, &d) != nil || d.Type != "diff" {
			continue
		}
		if parts[d.Path] == nil {
			paths = append(paths, d.Path)
		}
		parts[d.Path] = append(parts[d.Path], d)
	}
	rows := make([]toolRow, 0, len(paths))
	for _, p := range paths {
		rows = append(rows, editRow(p, parts[p]))
	}
	return rows
}

func editRow(path string, parts []codexDiff) toolRow {
	first := parts[0]
	if len(parts) == 1 {
		switch {
		case first.Meta.Kind == "delete":
			return toolRow{"Delete", map[string]any{"file_path": path}}
		case first.OldText == nil:
			return toolRow{"Write", map[string]any{"file_path": path, "content": first.NewText}}
		}
		return toolRow{"Edit", map[string]any{"file_path": path, "old_string": *first.OldText, "new_string": first.NewText}}
	}
	edits := make([]map[string]any, 0, len(parts))
	for _, d := range parts {
		was := ""
		if d.OldText != nil {
			was = *d.OldText
		}
		edits = append(edits, map[string]any{"old_string": was, "new_string": d.NewText})
	}
	return toolRow{"MultiEdit", map[string]any{"file_path": path, "edits": edits}}
}

// rows are what's shown of a tool: one, or one for each file it changes.
func (t *codexTool) rows() []toolRow {
	if rows := t.edits(); len(rows) > 0 {
		return rows
	}
	name, input := t.render()
	return []toolRow{{name, input}}
}

// makesPicture is the title codex-acp gives the tool that draws one.
const makesPicture = "Image generation"

// picture is a picture Codex drew: the file it's in, once it is, and what it was asked for.
func (t *codexTool) picture() (path, prompt string) {
	var out struct {
		SavedPath     string `json:"savedPath"`
		RevisedPrompt string `json:"revisedPrompt"`
	}
	json.Unmarshal(t.RawOutput, &out)
	return out.SavedPath, out.RevisedPrompt
}

// render names the tool and its input the way Claude Code would, so the app
// shows commands as commands and files as files.
func (t *codexTool) render() (string, map[string]any) {
	if t.Title == makesPicture {
		path, prompt := t.picture()
		in := map[string]any{"description": "a picture"}
		if path != "" {
			in["file_path"] = path
		}
		if prompt != "" {
			in["prompt"] = prompt
		}
		return "Image", in
	}
	switch t.Kind {
	case "execute":
		return "Bash", map[string]any{"command": t.command(), "description": t.Title}
	case "read":
		if path := t.path(); path != "" {
			return "Read", map[string]any{"file_path": path}
		}
		return "List", map[string]any{"description": strings.TrimPrefix(t.Title, "List files in ")}
	case "search":
		return "Grep", map[string]any{"pattern": t.Title}
	case "fetch":
		return "WebFetch", map[string]any{"url": t.Title}
	case "edit", "delete", "move":
		in := map[string]any{"description": t.Title}
		if path := t.path(); path != "" {
			in["file_path"] = path
		}
		return strings.ToUpper(t.Kind[:1]) + t.Kind[1:], in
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

// path is the file a tool is about, or "" when it names none.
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
	return ""
}

// pictureSaid is what there's to say of a picture, whose data is no text to show.
func (t *codexTool) pictureSaid() string {
	switch path, _ := t.picture(); {
	case t.Status == "failed":
		return "Codex couldn't make the picture."
	case path == "":
		return "Codex made a picture, but didn't say where it is."
	default:
		return "Saved to " + path
	}
}

// output is what the tool gave back, as text.
func (t *codexTool) output() string {
	if t.Title == makesPicture {
		return t.pictureSaid()
	}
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

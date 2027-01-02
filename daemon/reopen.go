package main

import (
	"encoding/json"
	"log"
	"os"
	"path/filepath"
)

// A daemon exits soon after the last window goes when nothing is running
// (-idle-exit). So that costs nothing, it notes the conversations it had open
// as it exits, and the next one opens them again: connecting brings back your
// conversations, idle until you send something (the agent starts then, going
// on with its own side of it).

type openConv struct {
	ClaudeID string `json:"claudeId"` // as in SessionInfo
	Agent    string `json:"agent,omitempty"`
	Mode     string `json:"mode,omitempty"`
	Model    string `json:"model,omitempty"`
}

// saveOpen writes the conversations open now to path (none: removes it). One you
// haven't sent anything in has nothing to open again.
func (a *Agents) saveOpen(path string) {
	if path == "" {
		return
	}
	infos := a.list() // oldest first
	var out []openConv
	for _, i := range infos {
		if i.ClaudeID == "" {
			continue
		}
		out = append(out, openConv{ClaudeID: i.ClaudeID, Agent: i.Agent, Mode: i.Mode, Model: i.Model})
	}
	if len(out) == 0 {
		os.Remove(path)
		return
	}
	os.MkdirAll(filepath.Dir(path), 0o700)
	b, _ := json.Marshal(out)
	if err := os.WriteFile(path, append(b, '\n'), 0o600); err != nil {
		log.Printf("noting open conversations: %v", err)
	}
}

// reopen opens what the last daemon noted, then forgets the note: a
// conversation closed from now on stays closed.
func (a *Agents) reopen(path string) {
	if path == "" {
		return
	}
	b, err := os.ReadFile(path)
	if err != nil {
		return
	}
	os.Remove(path)
	var list []openConv
	if err := json.Unmarshal(b, &list); err != nil {
		log.Printf("open conversations: %v", err)
		return
	}
	n := 0
	for _, c := range list {
		if _, err := a.resume(c.ClaudeID, agentKept{agent: c.Agent, mode: c.Mode, model: c.Model}); err != nil {
			log.Printf("reopening %s: %v", c.ClaudeID, err)
			continue
		}
		n++
	}
	if n > 0 {
		log.Printf("reopened %d conversation(s)", n)
	}
}

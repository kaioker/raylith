package main

import (
	"slices"
	"testing"
	"time"
)

// A turn's clock is the helper's, so a window opened later has it; and a message sent
// meanwhile is unread until Claude gets to it, which is a turn of its own.
func TestTurnClockAndUnread(t *testing.T) {
	a := NewAgents(&Server{root: t.TempDir()}, AgentConfig{})
	a.srv.agent = a
	s := a.create("", "", "", "")
	first, second := &UserMsg{N: 1}, &UserMsg{N: 2}
	s.mu.Lock()
	first.queued = !s.beginLocked()
	s.began = s.began.Add(-time.Minute)
	second.queued = !s.beginLocked()
	s.unpaired = []*UserMsg{first, second}
	s.mu.Unlock()
	check := func(when string, busy bool, atLeast, under time.Duration, unread ...int) {
		t.Helper()
		i := s.Info()
		if ran := time.Duration(i.BusyMs) * time.Millisecond; i.Busy != busy || ran < atLeast || ran > under || !slices.Equal(i.Unread, unread) {
			t.Errorf("%s: busy %v for %v, unread %v", when, i.Busy, ran, i.Unread)
		}
	}
	echo := func(uuid string) { s.onLine(nil, []byte(`{"type":"user","isReplay":true,"uuid":"`+uuid+`"}`)) }
	check("both sent", true, time.Minute, 2*time.Minute, 2)
	echo("u1")
	check("on the first", true, time.Minute, 2*time.Minute, 2)
	s.onLine(nil, []byte(`{"type":"result","subtype":"success"}`))
	check("the first is done", false, 0, 0)
	echo("u2")
	check("on the second", true, 0, 30*time.Second)
	s.onLine(nil, []byte(`{"type":"stream_event","parent_tool_use_id":"x"}`))
	s.onLine(nil, []byte(`{"type":"result","subtype":"success"}`))
	s.onLine(nil, []byte(`{"type":"stream_event","parent_tool_use_id":"x"}`))
	check("only a helper of its own goes on", false, 0, 0)
	s.onLine(nil, []byte(`{"type":"stream_event"}`))
	check("of its own accord", true, 0, 30*time.Second)
}

package main

import (
	"slices"
	"testing"
	"time"
)

// A turn's clock is the helper's, so a window opened later has it; and a message sent
// is unread until Claude picks it up: at once when it's idle, or in a turn of its own.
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
	check("both sent", true, time.Minute, 2*time.Minute, 1, 2)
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

// A claude that doesn't echo has your message once it says something, and not the ones after.
func TestUnreadWithoutEcho(t *testing.T) {
	a := NewAgents(&Server{root: t.TempDir()}, AgentConfig{})
	a.srv.agent = a
	s := a.create("", "", "", "")
	s.mu.Lock()
	for n := 1; n <= 3; n++ {
		s.unpaired = append(s.unpaired, &UserMsg{N: n, queued: !s.beginLocked()})
	}
	s.mu.Unlock()
	check := func(when string, unread ...int) {
		t.Helper()
		if got := s.Info().Unread; !slices.Equal(got, unread) {
			t.Errorf("%s: unread %v, not %v", when, got, unread)
		}
	}
	check("all sent", 1, 2, 3)
	s.onLine(nil, []byte(`{"type":"stream_event","parent_tool_use_id":"x"}`))
	check("a helper of its own is no answer", 1, 2, 3)
	s.onLine(nil, []byte(`{"type":"stream_event"}`))
	check("on the first", 2, 3)
	s.onLine(nil, []byte(`{"type":"result","subtype":"success"}`))
	check("done for now")
	s.onLine(nil, []byte(`{"type":"user","isReplay":true,"uuid":"u1"}`))
	s.onLine(nil, []byte(`{"type":"user","isReplay":true,"uuid":"u2"}`))
	s.onLine(nil, []byte(`{"type":"assistant","message":{}}`))
	check("on the second", 3)
}

func TestCodexUnread(t *testing.T) {
	a := NewAgents(&Server{root: t.TempDir()}, AgentConfig{})
	a.srv.agent = a
	s := a.create(agentCodex, "", "", "")
	s.mu.Lock()
	s.beginLocked()
	s.codex.unread = 4
	s.mu.Unlock()
	if got := s.Info().Unread; !slices.Equal(got, []int{4}) {
		t.Errorf("just sent: unread %v", got)
	}
	s.codexAnswered()
	if got := s.Info().Unread; got != nil {
		t.Errorf("answered: unread %v", got)
	}
}

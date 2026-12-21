package main

import (
	"encoding/json"
	"testing"
	"time"
)

func TestIdleExitIsSetLive(t *testing.T) {
	s := &Server{}
	for in, want := range map[string]time.Duration{"24h": 24 * time.Hour, "0s": 0, "0": 0, "never": never, "90m": 90 * time.Minute} {
		raw, _ := json.Marshal(map[string]string{"idleExit": in})
		if _, err := s.handleIdle(nil, raw); err != nil {
			t.Fatalf("%s: %v", in, err)
		}
		if got := time.Duration(s.idleExit.Load()); got != want {
			t.Fatalf("%s: %v, want %v", in, got, want)
		}
	}
	for _, bad := range []string{"", "soon", "-1h"} {
		raw, _ := json.Marshal(map[string]string{"idleExit": bad})
		if _, err := s.handleIdle(nil, raw); err == nil {
			t.Fatalf("%q taken", bad)
		}
	}
}

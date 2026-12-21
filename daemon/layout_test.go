package main

import (
	"encoding/json"
	"testing"
)

func TestLayoutKeptWhileRunning(t *testing.T) {
	s := &Server{handlers: map[string]handler{}}
	registerLayout(s)
	got, err := s.handlers["layout.get"](nil, nil)
	if err != nil || len(got.(map[string]any)) != 0 {
		t.Fatalf("a new daemon has none: %v %v", got, err)
	}
	if _, err := s.handlers["layout.set"](nil, json.RawMessage(`{"layout":{"tabs":[{"file":"a.go"}],"active":0}}`)); err != nil {
		t.Fatal(err)
	}
	got, _ = s.handlers["layout.get"](nil, nil)
	b, _ := json.Marshal(got)
	if string(b) != `{"layout":{"tabs":[{"file":"a.go"}],"active":0}}` {
		t.Fatalf("got %s", b)
	}
	big := make([]byte, maxLayout+10)
	for i := range big {
		big[i] = 'a'
	}
	if _, err := s.handlers["layout.set"](nil, json.RawMessage(`{"layout":"`+string(big)+`"}`)); err == nil {
		t.Fatal("too large taken")
	}
}

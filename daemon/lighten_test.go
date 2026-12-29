package main

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestLighten(t *testing.T) {
	big := strings.Repeat("A", 4000)
	pic := `{"type":"user","n":12345678901234567890,"message":{"content":[{"type":"tool_result","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"` + big + `"}}]}]},"tool_use_result":{"file":{"base64":"` + big + `","type":"image/png"}}}`
	got := string(lighten(json.RawMessage(pic)))
	if strings.Contains(got, "AAAA") || !strings.Contains(got, "image/png") || !strings.Contains(got, "12345678901234567890") {
		t.Errorf("got %.300s", got)
	}
	// text that only talks about it is left alone, to the byte
	for _, s := range []string{`{"text":"base64 ` + big + `"}`, `{"data":"` + big + `","note":"base64"}`, `{"a": 1}`} {
		if string(lighten(json.RawMessage(s))) != s {
			t.Errorf("changed %.60s", s)
		}
	}
	if im := lightImages([]Image{{MediaType: "image/png", Data: big}}); len(im) != 1 || im[0].Data != "" || im[0].MediaType != "image/png" {
		t.Errorf("got %+v", im)
	}
}

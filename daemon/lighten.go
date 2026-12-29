package main

import (
	"bytes"
	"encoding/json"
)

// Pictures travel as base64, megabytes each. The conversation only says they
// were there, so what's kept and sent to the windows leaves their data out; the
// agent has its own copy.

const heavy = 1 << 10 // shorter ones aren't worth the parsing

// lighten blanks the picture data in one of the agent's messages.
func lighten(m json.RawMessage) json.RawMessage {
	if len(m) < heavy || !bytes.Contains(m, []byte(`base64`)) {
		return m
	}
	d := json.NewDecoder(bytes.NewReader(m))
	d.UseNumber()
	var v any
	if d.Decode(&v) != nil || !blank(v, 0) {
		return m
	}
	b, err := json.Marshal(v)
	if err != nil {
		return m
	}
	return b
}

// blank empties base64 data anywhere in v: a source's {"type":"base64","data":…},
// and a file's {"base64":…}. It reports whether there was any.
func blank(v any, depth int) bool {
	if depth > 32 {
		return false
	}
	found := false
	switch v := v.(type) {
	case []any:
		for _, x := range v {
			found = blank(x, depth+1) || found
		}
	case map[string]any:
		for k, x := range v {
			s, isText := x.(string)
			if isText && len(s) >= heavy && (k == "base64" || k == "data" && v["type"] == "base64") {
				v[k] = ""
				found = true
			} else if !isText {
				found = blank(x, depth+1) || found
			}
		}
	}
	return found
}

// lightImages is images with their count and kinds, without their data.
func lightImages(images []Image) []Image {
	out := make([]Image, len(images))
	for i, im := range images {
		out[i] = Image{MediaType: im.MediaType}
	}
	return out
}

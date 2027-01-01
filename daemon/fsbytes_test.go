package main

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestFSBytes(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir()) // /var is a link on macOS
	if err != nil {
		t.Fatal(err)
	}
	body := strings.Repeat("0123456789", 300) // 3000 bytes
	if err := os.WriteFile(filepath.Join(root, "a.bin"), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	s := &Server{root: root}
	read := func(off int64, n int) *bytesPiece {
		t.Helper()
		raw, _ := json.Marshal(map[string]any{"path": "a.bin", "offset": off, "length": n})
		v, err := s.fsBytes(nil, raw)
		if err != nil {
			t.Fatal(err)
		}
		return v.(*bytesPiece)
	}
	var got []byte
	for off, i := int64(0), 0; i < 10; i++ {
		p := read(off, 1024)
		b, err := base64.StdEncoding.DecodeString(p.Data)
		if err != nil || p.Size != 3000 {
			t.Fatalf("piece %d: %v size %d", i, err, p.Size)
		}
		got = append(got, b...)
		off += int64(len(b))
		if p.EOF {
			break
		}
	}
	if string(got) != body {
		t.Fatalf("read %d bytes back, not the file", len(got))
	}
	if p := read(0, 0); len(p.Data) == 0 || p.EOF != true {
		t.Fatalf("no length reads a whole small file: %+v", p.EOF)
	}
	raw, _ := json.Marshal(map[string]any{"path": "../x", "offset": 0})
	if _, err := s.fsBytes(nil, raw); err == nil {
		t.Fatal("read outside the root")
	}
	raw, _ = json.Marshal(map[string]any{"path": "a.bin", "offset": -1})
	if _, err := s.fsBytes(nil, raw); err == nil {
		t.Fatal("read before the start")
	}
}

package main

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
)

// fs.upload writes a file dropped into the window, in chunks: the first chunk
// (offset 0) starts a hidden part file next to the target, later ones append,
// and the one with done renames it into place. Existing files are kept unless
// overwrite is set.


func (s *Server) fsUpload(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Path      string
		Data      string // base64
		Offset    int64
		Done      bool
		Overwrite bool
	}](raw)
	if err != nil {
		return nil, err
	}
	if p.Path == "" || strings.HasSuffix(p.Path, "/") {
		return nil, errors.New("upload needs a file name")
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	data, err := base64.StdEncoding.DecodeString(p.Data)
	if err != nil {
		return nil, err
	}
	if st, err := os.Stat(abs); err == nil && (st.IsDir() || !p.Overwrite) && p.Offset == 0 {
		if st.IsDir() {
			return nil, errors.New(p.Path + " is a folder")
		}
		return nil, errors.New(p.Path + " already exists")
	}
	if rel := filepath.ToSlash(p.Path); rel == ".raylith" || strings.HasPrefix(rel, ".raylith/") {
		if err := ensureRaylithDir(filepath.Join(s.root, ".raylith")); err != nil { // keeps it out of git
			return nil, err
		}
	}
	if err := os.MkdirAll(filepath.Dir(abs), 0o755); err != nil {
		return nil, err
	}
	part := filepath.Join(filepath.Dir(abs), ".raylith-up-"+filepath.Base(abs))
	flags := os.O_WRONLY | os.O_CREATE | os.O_APPEND
	if p.Offset == 0 {
		flags |= os.O_TRUNC
	} else if st, err := os.Stat(part); err != nil || st.Size() != p.Offset {
		return nil, errors.New("upload of " + p.Path + " lost its place: try again")
	}
	f, err := os.OpenFile(part, flags, 0o644)
	if err != nil {
		return nil, err
	}
	if _, err := f.Write(data); err != nil {
		f.Close()
		os.Remove(part)
		return nil, err
	}
	if err := f.Close(); err != nil {
		os.Remove(part)
		return nil, err
	}
	if p.Done {
		if err := os.Rename(part, abs); err != nil {
			os.Remove(part)
			return nil, err
		}
	}
	return nil, nil
}

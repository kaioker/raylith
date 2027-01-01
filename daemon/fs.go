package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"unicode/utf8"
)

// Paths on the wire are relative to the root and use forward slashes, whatever OS the
// daemon runs on. A file outside the project goes by its whole path (see anywhere).

const maxReadBytes = 10 << 20

// hidden from the file tree, its search and the watcher
var ignoredNames = map[string]bool{
	".git": true, "node_modules": true, ".venv": true, "__pycache__": true,
	"target": true, ".DS_Store": true, ".next": true, ".cache": true,
}

func registerFS(s *Server) {
	s.handlers["fs.list"] = s.fsList
	s.handlers["fs.read"] = s.fsRead
	s.handlers["fs.write"] = s.fsWrite
	s.handlers["fs.find"] = s.fsFind
	registerFileOps(s)
	s.handlers["fs.upload"] = s.fsUpload
	registerFSBytes(s)
}

// resolve maps a wire path to an absolute path in the project. A link in it leads where it
// leads, outside the project too, as in the terminal beside it: this keeps a path from
// climbing out by mistake, not a login from its own files.
func (s *Server) resolve(rel string) (string, error) {
	rel = strings.TrimPrefix(filepath.ToSlash(rel), "/")
	abs := filepath.Join(s.root, filepath.FromSlash(rel))
	if !within(s.root, abs) {
		return "", errors.New("path outside project")
	}
	return abs, nil
}

// anywhere is resolve, for the calls an open file needs: a whole path is a file outside
// the project, opened with `open` in a terminal or from what an agent said.
func (s *Server) anywhere(path string) (string, error) {
	if abs := filepath.FromSlash(path); filepath.IsAbs(abs) {
		return filepath.Clean(abs), nil
	}
	return s.resolve(path)
}

func within(root, p string) bool {
	r, err := filepath.Rel(root, p)
	return err == nil && r != ".." && !strings.HasPrefix(r, ".."+string(filepath.Separator))
}

func (s *Server) wirePath(abs string) string {
	r, err := filepath.Rel(s.root, abs)
	if err != nil || !within(s.root, abs) {
		return filepath.ToSlash(abs)
	}
	if r == "." {
		return ""
	}
	return filepath.ToSlash(r)
}

type entry struct {
	Name string `json:"name"`
	Path string `json:"path"`
	Dir  bool   `json:"dir"`
	Link string `json:"link,omitempty"`   // where a symlink leads, as it's written
	Gone bool   `json:"broken,omitempty"` // and there's nothing there
}

func (s *Server) fsList(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	des, err := os.ReadDir(abs)
	if err != nil {
		return nil, err
	}
	out := make([]entry, 0, len(des))
	for _, de := range des {
		if ignoredNames[de.Name()] {
			continue
		}
		full := filepath.Join(abs, de.Name())
		e := entry{Name: de.Name(), Path: s.wirePath(full), Dir: de.IsDir()}
		if de.Type()&os.ModeSymlink != 0 {
			e.Link, _ = os.Readlink(full)
			st, err := os.Stat(full)
			e.Dir, e.Gone = err == nil && st.IsDir(), err != nil
		}
		out = append(out, e)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Dir != out[j].Dir {
			return out[i].Dir
		}
		return strings.ToLower(out[i].Name) < strings.ToLower(out[j].Name)
	})
	return out, nil
}

func (s *Server) fsRead(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.anywhere(p.Path)
	if err != nil {
		return nil, err
	}
	st, err := os.Stat(abs)
	if err != nil {
		return nil, err
	}
	if !st.Mode().IsRegular() && !st.IsDir() {
		return nil, errors.New("that isn't a plain file") // reading a pipe would wait for its writer
	}
	s.watcher.follow(abs)
	if st.Size() > maxReadBytes {
		return map[string]any{"tooLarge": true, "size": st.Size()}, nil
	}
	b, err := os.ReadFile(abs)
	if err != nil {
		return nil, err
	}
	if isBinary(b) {
		return map[string]any{"binary": true, "size": st.Size()}, nil
	}
	return map[string]any{"content": string(b), "size": st.Size()}, nil
}

func isBinary(b []byte) bool {
	head := b
	if len(head) > 8000 {
		head = head[:8000]
	}
	return bytes.IndexByte(head, 0) >= 0 || !utf8.Valid(head[:validPrefix(head)])
}

// validPrefix trims a possibly cut-off trailing UTF-8 sequence before validating.
func validPrefix(b []byte) int {
	n := len(b)
	for i := 0; i < 3 && n > 0 && !utf8.RuneStart(b[n-1]); i++ {
		n--
	}
	if n > 0 && b[n-1] >= 0xC0 {
		n--
	}
	return n
}

func (s *Server) fsWrite(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Path    string
		Content string
	}](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.anywhere(p.Path)
	if err != nil {
		return nil, err
	}
	// A link stays one: what it leads to is what's written.
	if real, err := filepath.EvalSymlinks(abs); err == nil {
		abs = real
	} else if st, err := os.Lstat(abs); err == nil && st.Mode()&os.ModeSymlink != 0 {
		return nil, fmt.Errorf("%s is a link to something that isn't there", p.Path)
	}
	mode := os.FileMode(0o644)
	if st, err := os.Stat(abs); err == nil {
		mode = st.Mode().Perm()
	}
	if err := os.MkdirAll(filepath.Dir(abs), 0o755); err != nil {
		return nil, err
	}
	// Write to a temp file and rename, so a crash never leaves half a file.
	tmp, err := os.CreateTemp(filepath.Dir(abs), ".raylith-*")
	if err != nil {
		return nil, err
	}
	if _, err := tmp.WriteString(p.Content); err != nil {
		tmp.Close()
		os.Remove(tmp.Name())
		return nil, err
	}
	tmp.Close()
	os.Chmod(tmp.Name(), mode)
	if err := os.Rename(tmp.Name(), abs); err != nil {
		os.Remove(tmp.Name())
		return nil, err
	}
	return nil, nil
}

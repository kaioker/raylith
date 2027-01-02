package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// File operations behind the explorer's right-click menu: Inspect (fs.stat),
// rename, new file/folder, and delete, which moves things to .raylith/trash
// instead of removing them.

func registerFileOps(s *Server) {
	s.handlers["fs.stat"] = s.fsStat
	s.handlers["fs.rename"] = s.fsRename
	s.handlers["fs.mkdir"] = s.fsMkdir
	s.handlers["fs.create"] = s.fsCreate
	s.handlers["fs.trash"] = s.fsTrash
	registerDuplicate(s)
}

type statInfo struct {
	Path     string   `json:"path"`
	Abs      string   `json:"abs"`
	Dir      bool     `json:"dir"`
	Size     int64    `json:"size"`
	Modified int64    `json:"modified"` // unix ms
	Created  int64    `json:"created,omitempty"`
	Mode     string   `json:"mode"`
	Octal    string   `json:"octal"`
	Owner    string   `json:"owner,omitempty"`
	Group    string   `json:"group,omitempty"`
	Link     string   `json:"link,omitempty"` // symlink target
	MIME     string   `json:"mime,omitempty"`
	Binary   bool     `json:"binary"`
	Lines    int      `json:"lines,omitempty"`
	Encoding string   `json:"encoding,omitempty"`
	EOL      string   `json:"eol,omitempty"`
	Files    int      `json:"files,omitempty"`   // folders: everything inside, counted up to a limit
	Folders  int      `json:"folders,omitempty"` //
	Partial  bool     `json:"partial,omitempty"` // the count stopped early
	Git      *gitInfo `json:"git,omitempty"`
}

type gitInfo struct {
	Status  string `json:"status,omitempty"` // porcelain XY, "" when clean, "!!" ignored
	Tracked bool   `json:"tracked"`
	Commit  string `json:"commit,omitempty"`
	Author  string `json:"author,omitempty"`
	When    int64  `json:"when,omitempty"` // unix ms
	Subject string `json:"subject,omitempty"`
	Branch  string `json:"branch,omitempty"`
}

func (s *Server) fsStat(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.anywhere(p.Path)
	if err != nil {
		return nil, err
	}
	lst, err := os.Lstat(abs)
	if err != nil {
		return nil, err
	}
	info := statInfo{Path: s.wirePath(abs), Abs: abs}
	if lst.Mode()&os.ModeSymlink != 0 {
		info.Link, _ = os.Readlink(abs)
	}
	st, err := os.Stat(abs)
	if err != nil {
		st = lst // a dangling link
	}
	info.Dir = st.IsDir()
	info.Size = st.Size()
	info.Modified = st.ModTime().UnixMilli()
	info.Mode = st.Mode().String()
	info.Octal = fmt.Sprintf("%04o", st.Mode().Perm())
	info.Owner, info.Group, info.Created = ownerOf(st)

	if info.Dir {
		const limit = 50000
		var size int64
		n := 0
		filepath.WalkDir(abs, func(path string, d fs.DirEntry, err error) error {
			if err != nil || path == abs {
				return nil
			}
			if n++; n > limit {
				info.Partial = true
				return filepath.SkipAll
			}
			if d.IsDir() {
				info.Folders++
				return nil
			}
			info.Files++
			if fi, err := d.Info(); err == nil {
				size += fi.Size()
			}
			return nil
		})
		info.Size = size
	} else if st.Mode().IsRegular() {
		s.sniff(abs, &info)
	}
	info.Git = s.gitInfoFor(info.Path, info.Dir)
	return info, nil
}

// sniff reads the start of a file for its type, and counts lines in text files
// up to 50 MB.
func (s *Server) sniff(abs string, info *statInfo) {
	f, err := os.Open(abs)
	if err != nil {
		return
	}
	defer f.Close()
	head := make([]byte, 8000)
	n, _ := io.ReadFull(f, head)
	head = head[:n]
	info.MIME = http.DetectContentType(head)
	info.Binary = isBinary(head)
	if info.Binary {
		return
	}
	switch {
	case bytes.HasPrefix(head, []byte{0xEF, 0xBB, 0xBF}):
		info.Encoding = "UTF-8 with BOM"
	default:
		info.Encoding = "UTF-8"
	}
	if bytes.Contains(head, []byte("\r\n")) {
		info.EOL = "CRLF"
	} else if bytes.IndexByte(head, '\n') >= 0 {
		info.EOL = "LF"
	}
	if info.Size > 50<<20 {
		return
	}
	f.Seek(0, io.SeekStart)
	r := bufio.NewReaderSize(f, 64<<10)
	lines, last := 0, byte('\n')
	buf := make([]byte, 64<<10)
	for {
		k, err := r.Read(buf)
		if k > 0 {
			lines += bytes.Count(buf[:k], []byte{'\n'})
			last = buf[k-1]
		}
		if err != nil {
			break
		}
	}
	if info.Size > 0 && last != '\n' {
		lines++
	}
	info.Lines = lines
}

func (s *Server) gitInfoFor(rel string, dir bool) *gitInfo {
	at, target, err := s.beside(rel)
	if dir {
		at, err = s.resolve(rel)
		target = "."
	}
	if err != nil {
		return nil
	}
	if _, err := gitIn(at, "rev-parse", "--is-inside-work-tree"); err != nil {
		return nil
	}
	g := &gitInfo{}
	if b, err := gitIn(at, "rev-parse", "--abbrev-ref", "HEAD"); err == nil {
		g.Branch = strings.TrimSpace(string(b))
	}
	if out, err := gitIn(at, "status", "--porcelain=v1", "--ignored", "--", target); err == nil {
		for _, line := range strings.Split(string(out), "\n") {
			if len(line) >= 3 {
				g.Status = line[:2]
				break
			}
		}
	}
	if out, err := gitIn(at, "ls-files", "--", target); err == nil {
		g.Tracked = strings.TrimSpace(string(out)) != ""
	}
	if out, err := gitIn(at, "log", "-1", "--format=%h%x00%an%x00%at%x00%s", "--", target); err == nil {
		if f := strings.SplitN(strings.TrimSpace(string(out)), "\x00", 4); len(f) == 4 {
			g.Commit, g.Author, g.Subject = f[0], f[1], f[3]
			if t, err := strconv.ParseInt(f[2], 10, 64); err == nil {
				g.When = t * 1000
			}
		}
	}
	return g
}

func (s *Server) fsRename(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ From, To string }](raw)
	if err != nil {
		return nil, err
	}
	from, err := s.anywhere(p.From)
	if err != nil {
		return nil, err
	}
	to, err := s.anywhere(p.To)
	if err != nil {
		return nil, err
	}
	if from == s.root {
		return nil, errors.New("can't rename the project folder")
	}
	if _, err := os.Lstat(to); err == nil {
		return nil, fmt.Errorf("%s already exists", p.To)
	}
	if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
		return nil, err
	}
	return nil, os.Rename(from, to)
}

func (s *Server) fsMkdir(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	if _, err := os.Lstat(abs); err == nil {
		return nil, fmt.Errorf("%s already exists", p.Path)
	}
	return nil, os.MkdirAll(abs, 0o755)
}

// fsCreate makes an empty file, refusing to touch one that exists.
func (s *Server) fsCreate(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Path string }](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(abs), 0o755); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(abs, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
	if err != nil {
		if errors.Is(err, fs.ErrExist) {
			return nil, fmt.Errorf("%s already exists", p.Path)
		}
		return nil, err
	}
	return nil, f.Close()
}

// fsTrash moves paths into trash/<time>/ in the project's .raylith, keeping their relative
// layout, so a delete from the explorer can be undone by hand until trashgc.go
// removes it for good.
func (s *Server) fsTrash(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Paths []string }](raw)
	if err != nil {
		return nil, err
	}
	if err := s.makeKept("trash"); err != nil {
		return nil, err
	}
	dest := filepath.Join(s.kept, "trash", time.Now().Format(trashStamp))
	moved := []string{}
	for _, rel := range p.Paths {
		abs, err := s.resolve(rel)
		if err != nil {
			return map[string]any{"moved": moved}, err
		}
		if abs == s.root {
			return map[string]any{"moved": moved}, errors.New("can't delete the project folder")
		}
		place := abs // where it really is: a link may lead back into .raylith
		if dir, err := filepath.EvalSymlinks(filepath.Dir(abs)); err == nil {
			place = filepath.Join(dir, filepath.Base(abs))
		}
		if within(filepath.Join(s.root, ".raylith"), place) {
			return map[string]any{"moved": moved}, fmt.Errorf("can't delete %s: it's in Raylith's folder, where deleted files go. Old ones are cleared by themselves", rel)
		}
		to := filepath.Join(dest, filepath.FromSlash(s.wirePath(abs)))
		if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
			return map[string]any{"moved": moved}, err
		}
		if err := os.Rename(abs, to); errors.Is(err, syscall.EXDEV) {
			return map[string]any{"moved": moved}, fmt.Errorf("can't move %s to the trash: it's on another disk than the project. Delete it in the terminal", rel)
		} else if err != nil {
			return map[string]any{"moved": moved}, err
		}
		moved = append(moved, s.wirePath(abs))
	}
	return map[string]any{"moved": moved, "trash": s.wirePath(dest)}, nil
}

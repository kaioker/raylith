package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

// Duplicate, from the file tree: a copy beside each file or folder, named as
// Finder names them ("name copy.ext", then "name copy 2.ext"), folders whole.

func registerDuplicate(s *Server) {
	s.handlers["fs.duplicate"] = s.fsDuplicate
}

// fsDuplicate copies each of paths beside itself and says where the copies are.
func (s *Server) fsDuplicate(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Paths []string }](raw)
	if err != nil {
		return nil, err
	}
	made := []string{}
	for _, rel := range p.Paths {
		from, err := s.resolve(rel)
		if err != nil {
			return map[string]any{"made": made}, err
		}
		if from == s.root {
			return map[string]any{"made": made}, errors.New("can't duplicate the project folder")
		}
		if within(filepath.Join(s.root, ".raylith"), from) {
			return map[string]any{"made": made}, fmt.Errorf("can't duplicate %s", rel)
		}
		info, err := os.Lstat(from)
		if err != nil {
			return map[string]any{"made": made}, err
		}
		to := copyName(from, info.IsDir())
		if err := copyTree(from, to); err != nil {
			os.RemoveAll(to) // nothing half made
			return map[string]any{"made": made}, fmt.Errorf("couldn't duplicate %s: %v", rel, err)
		}
		made = append(made, s.wirePath(to))
	}
	return map[string]any{"made": made}, nil
}

// copyName is the first free "name copy.ext", "name copy 2.ext", … beside path.
func copyName(path string, dir bool) string {
	base := filepath.Base(path)
	stem, ext := base, ""
	if !dir {
		// ".env" has no extension, "a.tar.gz" keeps ".gz"
		if e := filepath.Ext(base); e != base {
			stem, ext = strings.TrimSuffix(base, e), e
		}
	}
	for n := 1; ; n++ {
		name := stem + " copy" + ext
		if n > 1 {
			name = fmt.Sprintf("%s copy %d%s", stem, n, ext)
		}
		to := filepath.Join(filepath.Dir(path), name)
		if _, err := os.Lstat(to); errors.Is(err, fs.ErrNotExist) {
			return to
		}
	}
}

// copyTree copies a file, a link (as a link) or a folder and all it holds to
// `to`, which mustn't exist, keeping permissions. Sockets and devices are left out.
func copyTree(from, to string) error {
	return filepath.WalkDir(from, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(from, p)
		if err != nil {
			return err
		}
		dst := filepath.Join(to, rel)
		info, err := os.Lstat(p)
		if err != nil {
			return err
		}
		switch mode := info.Mode(); {
		case mode&fs.ModeSymlink != 0:
			target, err := os.Readlink(p)
			if err != nil {
				return err
			}
			return os.Symlink(target, dst)
		case mode.IsDir():
			return os.Mkdir(dst, mode.Perm()|0o700)
		case mode.IsRegular():
			return copyFile(p, dst, mode.Perm())
		}
		return nil
	})
}

func copyFile(from, to string, perm fs.FileMode) error {
	in, err := os.Open(from)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(to, os.O_CREATE|os.O_EXCL|os.O_WRONLY, perm)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// The first commit of a project you publish. It takes everything git wouldn't
// ignore, apart from what looks out of place in a shared repository: keys,
// passwords, installed packages, big files. The window lists those, and each
// stays out unless you said to include it. The window's list isn't trusted to be
// whole: publishing looks again, so what was never shown is never sent either.

const (
	shownFlagged = 200 // how many the window lists; the rest is only counted
	rmBatch      = 100 // paths in one git command
)

// flagged says why a file looks out of place, or reports false.
func (s *Server) flagged(f string) (previewItem, bool) {
	var size int64
	if st, err := os.Lstat(filepath.Join(s.root, filepath.FromSlash(f))); err == nil {
		size = st.Size()
	}
	item := previewItem{Path: f, Why: secretFile(f), Size: size}
	item.secret = item.Why != ""
	switch {
	case size >= ghBlockSize:
		item.Why, item.Block = "over GitHub's 100 MB limit", true
	case item.secret:
	case size >= ghWarnSize:
		item.Why = "large file"
	default:
		return item, false
	}
	return item, true
}

// sortOut divides files into what goes up for sure and what looks out of place,
// keys and passwords first.
func (s *Server) sortOut(files []string) preview {
	p := preview{Warnings: []previewItem{}}
	deps := map[string]int{} // node_modules folders and how many files in them
	for _, f := range files {
		if i := strings.Index("/"+f, "/node_modules/"); i >= 0 {
			deps[f[:i+len("node_modules")]]++
			continue
		}
		if item, odd := s.flagged(f); odd {
			p.Warnings = append(p.Warnings, item)
		} else {
			p.Files++
			p.Bytes += item.Size
		}
	}
	for dir, n := range deps {
		p.Warnings = append(p.Warnings, previewItem{Path: dir + "/", Why: fmt.Sprintf("installed packages (%d files)", n)})
	}
	sort.Slice(p.Warnings, func(i, j int) bool {
		a, b := p.Warnings[i], p.Warnings[j]
		if a.secret != b.secret {
			return a.secret
		}
		return a.Path < b.Path
	})
	return p
}

func (s *Server) gitPreview(c *Conn, _ json.RawMessage) (any, error) {
	files, err := s.untracked()
	if err != nil {
		return nil, err
	}
	p := s.sortOut(files)
	if over := len(p.Warnings) - shownFlagged; over > 0 {
		p.Warnings, p.More = p.Warnings[:shownFlagged], over
	}
	return p, nil
}

// staysOut lists the files that look out of place and weren't asked for, and
// what the window said to leave out.
func (s *Server) staysOut(files []string, req publishReq) []string {
	wanted := map[string]bool{}
	for _, p := range req.Include {
		wanted[p] = true
	}
	out, have := []string{}, map[string]bool{}
	for _, w := range s.sortOut(files).Warnings {
		if w.Block || !wanted[w.Path] {
			out, have[w.Path] = append(out, w.Path), true
		}
	}
	for _, p := range req.Exclude {
		if p != "" && !have[p] {
			out, have[p] = append(out, p), true
		}
	}
	return out
}

// firstCommit makes the first commit, without what should stay out.
func (s *Server) firstCommit(ctx context.Context, req publishReq) error {
	files, err := s.untracked()
	if err != nil {
		return err
	}
	if err := s.leaveOut(s.staysOut(files, req)); err != nil {
		return err
	}
	if err := s.ensureIdentity(ctx); err != nil {
		return err
	}
	if _, err := s.git("add", "-A"); err != nil {
		return err
	}
	// .gitignore doesn't hold back a file that was staged before, one that a
	// .gitignore deeper down asks for, or one that appeared just now
	staged, err := s.lsFiles("--cached")
	if err != nil {
		return err
	}
	if err := s.unstage(s.staysOut(staged, req)); err != nil {
		return err
	}
	_, err = s.git("commit", "--quiet", "--allow-empty", "-m", "Initial commit")
	return err
}

// unstage takes paths out of what will be committed. The files stay where they are.
func (s *Server) unstage(paths []string) error {
	for len(paths) > 0 {
		n := min(rmBatch, len(paths))
		args := []string{"--literal-pathspecs", "rm", "-r", "-f", "--cached", "--quiet", "--ignore-unmatch", "--"}
		if _, err := s.git(append(args, paths[:n]...)...); err != nil {
			return fmt.Errorf("couldn't leave out %s, so nothing was published: %w", paths[0], err)
		}
		paths = paths[n:]
	}
	return nil
}

package main

import (
	"encoding/json"
	"io/fs"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode"
)

// fs.find: fuzzy file and folder search for @-mentions (and later quick open).
// The project's paths are listed once and reused for a few seconds.

const maxIndexed = 200000

type fileIndex struct {
	mu    sync.Mutex
	at    time.Time
	paths []indexed
}

type indexed struct {
	path string // wire path
	dir  bool
}

func (s *Server) findIndex() []indexed {
	s.index.mu.Lock()
	defer s.index.mu.Unlock()
	if time.Since(s.index.at) < 10*time.Second && s.index.paths != nil {
		return s.index.paths
	}
	var out []indexed
	filepath.WalkDir(s.root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			if d != nil && d.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		if p == s.root {
			return nil
		}
		if ignoredNames[d.Name()] || d.Name() == ".raylith" { // what you deleted isn't found
			if d.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		if len(out) >= maxIndexed {
			return filepath.SkipAll
		}
		out = append(out, indexed{s.wirePath(p), d.IsDir()})
		return nil
	})
	s.index.paths, s.index.at = out, time.Now()
	return out
}

type findHit struct {
	Path  string `json:"path"`
	Dir   bool   `json:"dir"`
	score int
}

func (s *Server) fsFind(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Query string `json:"query"`
		Limit int    `json:"limit"`
	}](raw)
	if err != nil {
		return nil, err
	}
	if p.Limit <= 0 || p.Limit > 200 {
		p.Limit = 50
	}
	q := strings.ToLower(strings.TrimSpace(p.Query))
	var hits []findHit
	for _, e := range s.findIndex() {
		sc, ok := fuzzyScore(q, e.path)
		if ok {
			hits = append(hits, findHit{e.path, e.dir, sc})
		}
	}
	sort.Slice(hits, func(i, j int) bool {
		if hits[i].score != hits[j].score {
			return hits[i].score > hits[j].score
		}
		return len(hits[i].Path) < len(hits[j].Path)
	})
	if len(hits) > p.Limit {
		hits = hits[:p.Limit]
	}
	if hits == nil {
		hits = []findHit{}
	}
	return hits, nil
}

// fuzzyScore matches q's characters in order within path. Matches in the file
// name, at word starts and in runs score higher; shallow paths win ties.
func fuzzyScore(q, path string) (int, bool) {
	if q == "" {
		return -strings.Count(path, "/")*10 - len(path), true
	}
	lp := strings.ToLower(path)
	base := strings.LastIndex(lp, "/") + 1
	score, pi, run := 0, 0, 0
	for _, qc := range q {
		found := false
		for pi < len(lp) {
			c := rune(lp[pi])
			pi++
			if c == qc {
				found = true
				score += 1
				if pi-1 >= base {
					score += 3
				}
				if pi-1 == 0 || !unicode.IsLetter(rune(lp[pi-2])) && !unicode.IsDigit(rune(lp[pi-2])) {
					score += 4
				}
				run++
				score += run * 2
				break
			}
			run = 0
		}
		if !found {
			return 0, false
		}
	}
	if strings.Contains(lp[base:], q) {
		score += 20
	}
	return score - strings.Count(path, "/"), true
}

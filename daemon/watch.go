package main

import (
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/fsnotify/fsnotify"
)

// Watcher pushes "fs.changed" events so open editors and the file tree see
// edits made by the agent, the terminal, or anything else on the host.
type Watcher struct {
	srv *Server
	w   *fsnotify.Watcher

	mu      sync.Mutex
	pending map[string]struct{}
	timer   *time.Timer
}

func StartWatcher(s *Server) *Watcher {
	fw, err := fsnotify.NewWatcher()
	if err != nil {
		log.Printf("file watching disabled: %v", err)
		return nil
	}
	w := &Watcher{srv: s, w: fw, pending: map[string]struct{}{}}
	w.addTree(s.root)
	go w.loop()
	return w
}

// fsnotify is not recursive on any OS, so add every folder ourselves.
func (w *Watcher) addTree(dir string) {
	filepath.WalkDir(dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil || !d.IsDir() {
			return nil
		}
		if p != dir && ignoredNames[d.Name()] {
			return filepath.SkipDir
		}
		if err := w.w.Add(p); err != nil {
			log.Printf("watch %s: %v", p, err)
			return filepath.SkipDir
		}
		return nil
	})
}

func (w *Watcher) loop() {
	for {
		select {
		case ev, ok := <-w.w.Events:
			if !ok {
				return
			}
			if w.ignored(ev.Name) {
				continue
			}
			if ev.Has(fsnotify.Create) {
				if st, err := os.Stat(ev.Name); err == nil && st.IsDir() {
					w.addTree(ev.Name)
				}
			}
			w.queue(ev.Name)
		case err, ok := <-w.w.Errors:
			if !ok {
				return
			}
			log.Printf("watch error: %v", err)
		}
	}
}

func (w *Watcher) ignored(p string) bool {
	rel := w.srv.wirePath(p)
	if rel == "" {
		return true
	}
	for _, part := range strings.Split(rel, "/") {
		if ignoredNames[part] {
			return true
		}
	}
	return strings.HasPrefix(filepath.Base(p), ".raylith-")
}

// queue debounces bursts (an agent edit or `git checkout` touches many files).
func (w *Watcher) queue(p string) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.pending[w.srv.wirePath(p)] = struct{}{}
	if w.timer == nil {
		w.timer = time.AfterFunc(150*time.Millisecond, w.flush)
	}
}

func (w *Watcher) flush() {
	w.mu.Lock()
	paths := make([]string, 0, len(w.pending))
	for p := range w.pending {
		paths = append(paths, p)
	}
	w.pending = map[string]struct{}{}
	w.timer = nil
	w.mu.Unlock()
	w.srv.Broadcast("fs.changed", map[string]any{"paths": paths})
}

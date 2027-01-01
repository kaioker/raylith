package main

import (
	"errors"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/fsnotify/fsnotify"
)

// Watcher pushes "fs.changed" events so open editors and the file tree see
// edits made by the agent, the terminal, or anything else on the host.
type Watcher struct {
	srv  *Server
	w    *fsnotify.Watcher
	home bool // the project is the home folder

	mu      sync.Mutex
	outside map[string]bool // files outside the project that are open
	pending map[string]struct{}
	timer   *time.Timer

	amu    sync.Mutex
	budget int  // descriptors still free for watching (kqueue needs one per file)
	full   bool // ran out: folders past this point don't refresh live
}

// build output and caches: huge, machine-written, not worth watching
var unwatchedNames = map[string]bool{
	".build": true, "DerivedData": true, "Pods": true, ".gradle": true, ".terraform": true,
	".tox": true, ".mypy_cache": true, ".pytest_cache": true, ".ruff_cache": true, "venv": true,
	".nuxt": true, ".svelte-kit": true, ".turbo": true, ".parcel-cache": true, ".angular": true,
	"bower_components": true, ".dart_tool": true, ".pub-cache": true, ".zig-cache": true, "zig-out": true,
}

// kqueue (macOS, BSD) holds an open descriptor for every file in a watched
// folder; inotify (Linux) and Windows need one handle per folder.
var perFileWatch = runtime.GOOS == "darwin" || strings.HasSuffix(runtime.GOOS, "bsd")

func StartWatcher(s *Server, fileLimit uint64) *Watcher {
	fw, err := fsnotify.NewWatcher()
	if err != nil {
		log.Printf("file watching disabled: %v", err)
		return nil
	}
	// leave room for the server, terminals, Claude and git
	budget := int(fileLimit) - 512
	if fileLimit > 4096 {
		budget = int(fileLimit) * 3 / 4
	}
	w := &Watcher{srv: s, w: fw, home: isHome(s.root), pending: map[string]struct{}{}, outside: map[string]bool{}, budget: budget}
	go func() {
		w.addTree(s.root)
		w.loop()
	}()
	return w
}

// fsnotify is not recursive on any OS, so add every folder ourselves, until
// the descriptor budget or the system's watch limit runs out.
func (w *Watcher) addTree(dir string) {
	w.amu.Lock()
	defer w.amu.Unlock()
	if w.full {
		return
	}
	filepath.WalkDir(dir, func(p string, d fs.DirEntry, err error) error {
		if err != nil || !d.IsDir() || w.full {
			if w.full {
				return filepath.SkipAll
			}
			return nil
		}
		if p != dir && (ignoredNames[d.Name()] || unwatchedNames[d.Name()]) || w.raylithDepth(p) > 0 {
			return filepath.SkipDir
		}
		cost := 1
		if perFileWatch {
			if ents, err := os.ReadDir(p); err == nil {
				cost += len(ents)
			}
		}
		if cost > w.budget {
			w.stop(p, "too many files to watch")
			return filepath.SkipAll
		}
		if err := w.w.Add(p); err != nil {
			if errors.Is(err, syscall.EMFILE) || errors.Is(err, syscall.ENFILE) || errors.Is(err, syscall.ENOSPC) {
				w.stop(p, err.Error())
				return filepath.SkipAll
			}
			return filepath.SkipDir // unreadable folder: skip it quietly
		}
		w.budget -= cost
		return nil
	})
}

func (w *Watcher) stop(at, why string) {
	w.full = true
	log.Printf("file watching stopped at %s (%s): edits in folders past it won't refresh by themselves", w.srv.wirePath(at), why)
}

func (w *Watcher) loop() {
	for {
		select {
		case ev, ok := <-w.w.Events:
			if !ok {
				return
			}
			if !within(w.srv.root, ev.Name) {
				if w.follows(ev.Name) {
					w.queue(ev.Name)
				}
				continue
			}
			if w.ignored(ev.Name) {
				continue
			}
			if ev.Has(fsnotify.Create) {
				if st, err := os.Stat(ev.Name); err == nil && st.IsDir() {
					w.addTree(ev.Name)
				} else if perFileWatch {
					w.amu.Lock()
					w.budget-- // kqueue opens the new file too
					w.amu.Unlock()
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

// the most files outside the project that are watched; past it they don't refresh live
const maxOutside = 200

// follow watches a file outside the project, once it's opened: its folder, as most
// programs put a new file in an old one's place. What else is in there says nothing.
func (w *Watcher) follow(abs string) {
	if w == nil || within(w.srv.root, abs) {
		return
	}
	w.mu.Lock()
	known := w.outside[abs] || len(w.outside) >= maxOutside
	if !known {
		w.outside[abs] = true
	}
	w.mu.Unlock()
	if known {
		return
	}
	w.amu.Lock()
	defer w.amu.Unlock()
	dir := filepath.Dir(abs)
	cost := 1
	if perFileWatch {
		ents, _ := os.ReadDir(dir) // unreadable: it can't be watched either
		cost += len(ents)
	}
	if cost > w.budget {
		return
	}
	if err := w.w.Add(dir); err != nil {
		log.Printf("%s won't refresh by itself: %v", abs, err)
		return
	}
	w.budget -= cost
}

func (w *Watcher) follows(p string) bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.outside[p]
}

func (w *Watcher) ignored(p string) bool {
	rel := w.srv.wirePath(p)
	if rel == "" {
		return true
	}
	for _, part := range strings.Split(rel, "/") {
		if ignoredNames[part] || unwatchedNames[part] {
			return true
		}
	}
	return strings.HasPrefix(filepath.Base(p), ".raylith-") || w.raylithDepth(p) > 1
}

func isHome(dir string) bool {
	home, err := os.UserHomeDir()
	if err != nil {
		return false
	}
	a, err := os.Stat(home)
	if err != nil {
		return false
	}
	b, err := os.Stat(dir)
	return err == nil && os.SameFile(a, b)
}

// raylithDepth is how far p is into the part of a .raylith that isn't watched: 1 for the
// folder it starts at, 0 outside. The activity logs refresh as they're written; what's in
// the trash and attachments can be a lot. In the home folder it's Raylith's own .raylith,
// and one further down is another project's: neither is watched at all.
func (w *Watcher) raylithDepth(p string) int {
	parts := strings.Split(w.srv.wirePath(p), "/")
	at := slices.Index(parts, ".raylith")
	if at < 0 {
		return 0
	}
	if at == 0 && !w.home {
		at = slices.IndexFunc(parts, func(name string) bool { return slices.Contains(private, name) })
	}
	if at < 0 {
		return 0
	}
	return len(parts) - at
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

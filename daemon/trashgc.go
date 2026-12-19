package main

// Keeping .raylith/trash small. A delete in the explorer moves things to
// .raylith/trash/<time>/ (fsTrash), one folder per delete. raylithd removes
// those folders for good when they are
//   - older than trashLimits.maxAge, or
//   - more than maxBytes together, counting from the newest: a delete that
//     doesn't fit goes, smaller ones before it can stay.
// The last 24 hours are never touched and don't count towards the size, so a
// mistake can always be undone the same day, however big it was. Only folders
// named like fsTrash names them are considered; anything else in there is yours.

import (
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"sort"
	"sync"
	"time"
)

const (
	trashStamp = "2006-01-02_15-04-05.000" // the name of one delete's folder, local time
	trashGrace = 24 * time.Hour
	trashEvery = 6 * time.Hour
)

// trashLimits is when old deletes go for good; a zero field is no limit.
type trashLimits struct {
	maxAge   time.Duration
	maxBytes int64
}

// trashGC cleans one project's trash, one run at a time.
type trashGC struct {
	dir    string
	limits trashLimits
	mu     sync.Mutex
}

type trashBatch struct {
	name  string
	at    time.Time
	bytes int64
}

// loop cleans now and then every few hours, for as long as the daemon runs.
func (g *trashGC) loop() {
	g.run(time.Now())
	for now := range time.Tick(trashEvery) {
		g.run(now)
	}
}

// run deletes what is over the limits as of now; returns the folders removed.
func (g *trashGC) run(now time.Time) []string {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.limits.maxAge <= 0 && g.limits.maxBytes <= 0 {
		return nil
	}
	var removed []string
	var freed int64
	for _, b := range overLimits(readTrash(g.dir, now), now, g.limits) {
		if err := removeTree(filepath.Join(g.dir, b.name)); err != nil {
			log.Printf("trash: couldn't remove %s: %v", b.name, err)
			continue
		}
		removed = append(removed, b.name)
		freed += b.bytes
	}
	if len(removed) > 0 {
		log.Printf("trash: removed %d old deletes (%d MB)", len(removed), freed>>20)
	}
	return removed
}

// readTrash lists the deletes past the grace period. A trash folder that is
// really a link somewhere else is left alone.
func readTrash(dir string, now time.Time) []trashBatch {
	if st, err := os.Lstat(dir); err != nil || !st.IsDir() {
		return nil // usually: nothing was ever deleted
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		log.Printf("trash: %v", err)
		return nil
	}
	var out []trashBatch
	for _, e := range entries {
		at, err := time.ParseInLocation(trashStamp, e.Name(), time.Local)
		if err != nil || !e.IsDir() || now.Sub(at) < trashGrace {
			continue
		}
		out = append(out, trashBatch{e.Name(), at, diskSize(filepath.Join(dir, e.Name()))})
	}
	return out
}

// overLimits picks the batches to remove.
func overLimits(batches []trashBatch, now time.Time, l trashLimits) []trashBatch {
	sort.Slice(batches, func(i, j int) bool { return batches[i].at.After(batches[j].at) })
	var drop []trashBatch
	var kept int64
	for _, b := range batches {
		tooOld := l.maxAge > 0 && now.Sub(b.at) > l.maxAge
		tooBig := l.maxBytes > 0 && kept+b.bytes > l.maxBytes
		if tooOld || tooBig {
			drop = append(drop, b)
			continue
		}
		kept += b.bytes
	}
	return drop
}

// removeTree is os.RemoveAll that also gets through read-only folders (a Go
// module cache, for one). Links inside are removed, never followed.
func removeTree(path string) error {
	if os.RemoveAll(path) == nil {
		return nil
	}
	walkErr := filepath.WalkDir(path, func(p string, d fs.DirEntry, err error) error {
		if d != nil && d.IsDir() && err == nil {
			return os.Chmod(p, 0o700) // called before the folder is read
		}
		return nil // whatever is still in the way shows up in RemoveAll's error
	})
	if err := os.RemoveAll(path); err != nil {
		return err
	}
	return walkErr
}

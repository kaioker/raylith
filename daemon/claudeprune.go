package main

// Keeping Claude Code small on the host. Its native installer keeps every
// version it updates to in ~/.local/share/claude/versions (about 300 MB each)
// and points ~/.local/bin/claude at the newest, so a host gains ~300 MB a
// release. raylithd removes the old ones, keeping:
//   - the version ~/.local/bin/claude points at (the one in use),
//   - any newer version (the updater may be installing it),
//   - any version with a lock in ~/.local/state/claude/locks or a running process.
// Installs it can't read that way (npm, a copied claude.exe, an editor's bundled
// binary) are left alone. -keep-claude-versions turns this off.

import (
	"io/fs"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"
)

var (
	keepClaudeVersions bool
	pruneMu            sync.Mutex
	prunedAt           time.Time
)

var versionName = regexp.MustCompile(`^(\d+)\.(\d+)\.(\d+)$`)

// pruneClaudeSoon prunes in the background, at most every 30 minutes.
func pruneClaudeSoon(bin string) {
	if keepClaudeVersions {
		return
	}
	pruneMu.Lock()
	if time.Since(prunedAt) < 30*time.Minute {
		pruneMu.Unlock()
		return
	}
	prunedAt = time.Now()
	pruneMu.Unlock()
	go func() {
		removed, freed := pruneClaudeVersions(bin)
		if len(removed) > 0 {
			log.Printf("removed old Claude Code versions %s (%d MB)", strings.Join(removed, ", "), freed>>20)
		}
	}()
}

// pruneClaudeVersions deletes old versions next to the one bin resolves to.
func pruneClaudeVersions(bin string) (removed []string, freed int64) {
	real, err := filepath.EvalSymlinks(bin)
	if err != nil {
		return nil, 0
	}
	dir, current := filepath.Split(real)
	dir = filepath.Clean(dir)
	if filepath.Base(dir) != "versions" || filepath.Base(filepath.Dir(dir)) != "claude" || !versionName.MatchString(current) {
		return nil, 0
	}
	keep := map[string]bool{current: true}
	for _, v := range lockedVersions() {
		keep[v] = true
	}
	running, ok := runningVersions(dir)
	if !ok {
		return nil, 0 // can't see what's running: leave everything
	}
	for _, v := range running {
		keep[v] = true
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, 0
	}
	for _, e := range entries {
		name := e.Name()
		if keep[name] || !versionName.MatchString(name) || !olderVersion(name, current) {
			continue
		}
		path := filepath.Join(dir, name)
		size := diskSize(path)
		if err := os.RemoveAll(path); err != nil {
			log.Printf("couldn't remove old Claude Code %s: %v", name, err)
			continue
		}
		removed = append(removed, name)
		freed += size
	}
	return removed, freed
}

// olderVersion reports whether a sorts before b (both x.y.z).
func olderVersion(a, b string) bool {
	pa, pb := versionName.FindStringSubmatch(a), versionName.FindStringSubmatch(b)
	for i := 1; i <= 3; i++ {
		x, _ := strconv.Atoi(pa[i])
		y, _ := strconv.Atoi(pb[i])
		if x != y {
			return x < y
		}
	}
	return false
}

// lockedVersions are the versions Claude Code has marked in use.
func lockedVersions() []string {
	state := os.Getenv("XDG_STATE_HOME")
	if state == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return nil
		}
		state = filepath.Join(home, ".local", "state")
	}
	entries, _ := os.ReadDir(filepath.Join(state, "claude", "locks"))
	var out []string
	for _, e := range entries {
		out = append(out, strings.TrimSuffix(e.Name(), ".lock"))
	}
	return out
}

// runningVersions are the versions in dir that a process is running right now;
// ok is false when that can't be told.
func runningVersions(dir string) (out []string, ok bool) {
	add := func(path string) {
		path = strings.TrimSuffix(path, " (deleted)")
		if filepath.Dir(path) == dir {
			out = append(out, filepath.Base(path))
		}
	}
	if runtime.GOOS == "linux" {
		procs, _ := os.ReadDir("/proc")
		for _, p := range procs {
			if exe, err := os.Readlink(filepath.Join("/proc", p.Name(), "exe")); err == nil {
				add(exe)
			}
		}
		return out, true
	}
	if runtime.GOOS == "windows" {
		return nil, true // Windows won't delete a running .exe anyway
	}
	ps, err := exec.Command("ps", "-A", "-ww", "-o", "args=").Output()
	if err != nil {
		return nil, false
	}
	for _, line := range strings.Split(string(ps), "\n") {
		if f := strings.Fields(line); len(f) > 0 {
			add(f[0])
		}
	}
	return out, true
}

func diskSize(path string) int64 {
	var n int64
	filepath.WalkDir(path, func(_ string, d fs.DirEntry, err error) error {
		if err == nil && !d.IsDir() {
			if info, err := d.Info(); err == nil {
				n += info.Size()
			}
		}
		return nil
	})
	return n
}

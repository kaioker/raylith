package main

import (
	"encoding/json"
	"fmt"
	"io/fs"
	"log"
	"net"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// What the daemon on a host needs for itself is in ~/.raylith (the app's install.rs
// says what), with the program at its top and a folder per project, where -state is.
// Whoever can read that has the token, which is as good as a shell as this account, so
// it's ours alone: made sure of at the start and every second after. It stays small, as
// home folders are often on the system's partition. Without -state (on your own
// computer) there's no token to keep.

const (
	guardEvery = time.Second
	tidyEvery  = time.Hour
	logMax     = 512 << 10 // a project's log is cut when it passes this
	logKeep    = 128 << 10
	staleDir   = 90 * 24 * time.Hour // a project nobody opened for this long is forgotten
)

// ownDirs are the folders that lead to the state file, outermost first.
func ownDirs(state string) []string {
	dir := filepath.Dir(state)
	if projects := filepath.Dir(dir); filepath.Base(projects) == "projects" {
		return []string{filepath.Dir(projects), projects, dir}
	}
	return []string{dir}
}

// privateFolder makes the state file's folder and closes it to other accounts, or
// says why it can't.
func privateFolder(state string) error {
	dirs := ownDirs(state)
	if err := os.MkdirAll(dirs[len(dirs)-1], 0o700); err != nil {
		return err
	}
	for _, dir := range dirs {
		if _, err := closeToOthers(dir, 0o077); err != nil {
			return err
		}
	}
	return nil
}

// closeToOthers takes the permission bits in deny off path, and returns the ones it
// had. It fails if path isn't ours, is a link, or keeps them (some network disks do).
func closeToOthers(path string, deny fs.FileMode) (fs.FileMode, error) {
	st, err := os.Lstat(path)
	if err != nil {
		return 0, err
	}
	if st.Mode()&fs.ModeSymlink != 0 {
		return 0, fmt.Errorf("%s was replaced by a link", path)
	}
	if !isOurs(st) {
		owner, _, _ := ownerOf(st)
		return 0, fmt.Errorf("%s belongs to %s now", path, owner)
	}
	had := st.Mode().Perm() & deny
	if had == 0 {
		return 0, nil
	}
	if err := os.Chmod(path, st.Mode().Perm()&^deny); err != nil {
		return had, err
	}
	if st, err = os.Lstat(path); err != nil || st.Mode().Perm()&deny != 0 {
		return had, fmt.Errorf("%s can't be closed to other accounts", path)
	}
	return had, nil
}

// guardOwnFolder checks every second that the folder, the state file and the program
// are ours alone, puts permissions right, and calls stop if it can't or if others
// could read the token. closeKept does the same, where it can, for the files you deleted
// and attached.
func guardOwnFolder(state string, closeKept func() (fs.FileMode, error), stop func(why string)) {
	exe, _ := os.Executable()
	for range time.Tick(guardEvery) {
		if why := checkOwnFolder(state, exe); why != "" {
			stop(why)
			return
		}
		if had, err := closeKept(); had != 0 && err == nil {
			log.Printf("your trash and attachments in the project were open to other accounts (%03o): closed them again", had)
		}
	}
}

// checkOwnFolder is one round of guardOwnFolder: why the daemon must stop, or "".
func checkOwnFolder(state, exe string) string {
	// the bits that let the group, or everyone, get to the token: through every
	// folder and into the file
	group, all := true, true
	look := func(path string, deny, g, o fs.FileMode) error {
		had, err := closeToOthers(path, deny)
		if had != 0 && err == nil {
			log.Printf("%s was open to other accounts (%03o): closed it again", path, had)
		}
		group, all = group && had&g != 0, all && had&o != 0
		return err
	}
	for _, dir := range ownDirs(state) {
		if err := look(dir, 0o077, 0o010, 0o001); err != nil {
			return gone(err, dir)
		}
	}
	if err := look(state, 0o077, 0o040, 0o004); err != nil {
		return gone(err, state)
	}
	if group || all {
		return "other accounts could read Raylith's token on this server: connect again for a new one"
	}
	// another build may be put in its place by the app, so only who can change it counts
	if _, err := closeToOthers(exe, 0o022); err != nil && !os.IsNotExist(err) {
		return err.Error()
	}
	return ""
}

func gone(err error, path string) string {
	if os.IsNotExist(err) {
		return path + " was removed"
	}
	return err.Error()
}

// tidyOwnFolder keeps the log short while the daemon runs. At the start and then every
// day it also goes through all of this account's projects: old deletes and attachments
// go from their .raylith, also where nobody connects any more, and what's here for a
// project that hasn't been opened for a long time goes with them.
func tidyOwnFolder(dir string, trash trashLimits) {
	projects := filepath.Dir(dir)
	tidied := time.Time{}
	for now := time.Now(); ; now = <-time.After(tidyEvery) {
		trimLog(filepath.Join(dir, "daemon.log"), logMax, logKeep)
		if filepath.Base(projects) == "projects" && now.Sub(tidied) >= 24*time.Hour {
			tidyProjects(projects, dir, trash, now)
			tidied = now
		}
	}
}

func tidyProjects(projects, keep string, trash trashLimits, now time.Time) {
	entries, err := os.ReadDir(projects)
	if err != nil {
		log.Printf("tidying: %v", err)
		return
	}
	for _, e := range entries {
		dir := filepath.Join(projects, e.Name())
		if !e.IsDir() {
			continue
		}
		if b, err := os.ReadFile(filepath.Join(dir, "folder")); err == nil {
			tidyKept(strings.TrimSpace(string(b)), trash, now)
		}
		if dir == keep || running(dir) {
			continue // its own daemon sees to it
		}
		unused := now.Sub(lastUsed(dir))
		convs := filepath.Join(dir, "conversations")
		dropOldConvs(convs, nil, now)
		if unused >= staleDir {
			os.Remove(convs) // empty by now
			for _, f := range []string{"folder", "daemon.json", "daemon.json.tmp", "daemon.log", "open.json"} {
				os.Remove(filepath.Join(dir, f))
			}
			os.Remove(dir) // unless there's something in it that Raylith didn't put there
		}
	}
}

// lastUsed is when something in dir last changed (each connect writes a file).
func lastUsed(dir string) time.Time {
	var last time.Time
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		if e.IsDir() {
			continue // tidying changes its time
		}
		if st, err := e.Info(); err == nil && st.ModTime().After(last) {
			last = st.ModTime()
		}
	}
	return last
}

// running: the daemon noted in dir still answers.
func running(dir string) bool {
	var st stateInfo
	b, err := os.ReadFile(filepath.Join(dir, "daemon.json"))
	if err != nil || json.Unmarshal(b, &st) != nil {
		return false
	}
	c, err := net.DialTimeout("tcp", st.Addr, time.Second)
	if err != nil {
		return false
	}
	c.Close()
	return true
}

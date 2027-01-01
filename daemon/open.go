package main

// `open <file or folder>` in one of Raylith's terminals on a host shows it in the window
// the terminal is in, wherever it is on the disk. It's this program under another name:
// ~/.raylith/bin/open is a link to raylithd, and asks the running one over its port, with
// the token from its state file, which only this account can read.
//
// It's only for the terminals the daemon starts. On your own computer there's no state
// file, and `open` stays what it is there.

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
)

const (
	openStateEnv = "RAYLITH_STATE"    // the daemon's state file
	openTermEnv  = "RAYLITH_TERMINAL" // which of its terminals this is
	maxOpen      = 20                 // as many as one `open` takes: each is a tab
)

var errNoWindow = errors.New("no Raylith window is connected")

type openRequest struct {
	Term int    `json:"term"`
	Path string `json:"path"`
}

// runOpen is the command: it returns its exit status.
func runOpen(args []string, out io.Writer) int {
	if len(args) == 0 || args[0] == "-h" || args[0] == "--help" {
		fmt.Fprintln(out, "usage: open <file or folder>...   shows it in Raylith")
		return 2
	}
	if len(args) > maxOpen {
		fmt.Fprintf(out, "open: that's %d at once, and %d is the most\n", len(args), maxOpen)
		return 2
	}
	status := 0
	for _, a := range args {
		if err := askToOpen(a); err != nil {
			fmt.Fprintf(out, "open: %v\n", err)
			status = 1
		}
	}
	return status
}

// askToOpen asks the daemon of this terminal to show path in its window.
func askToOpen(path string) error {
	abs, err := filepath.Abs(path)
	if err != nil {
		return err
	}
	var st stateInfo
	b, err := os.ReadFile(os.Getenv(openStateEnv))
	if err != nil || json.Unmarshal(b, &st) != nil {
		return errors.New("this only works in a terminal in Raylith")
	}
	term, _ := strconv.Atoi(os.Getenv(openTermEnv)) // 0 is no terminal's: any window will do
	body, err := json.Marshal(openRequest{Term: term, Path: abs})
	if err != nil {
		return err
	}
	ask := http.Client{Timeout: 10 * time.Second, Transport: &http.Transport{}} // never through a proxy
	res, err := ask.Post("http://"+st.Addr+"/open?token="+url.QueryEscape(st.Token), "application/json", bytes.NewReader(body))
	if err != nil {
		return errors.New("Raylith's helper doesn't answer")
	}
	defer res.Body.Close()
	said, err := io.ReadAll(io.LimitReader(res.Body, 4<<10))
	if err != nil {
		return err
	}
	if res.StatusCode != http.StatusNoContent {
		return errors.New(strings.TrimSpace(string(said)))
	}
	return nil
}

// serveOpen answers it. (ServeHTTP has checked the token.)
func (s *Server) serveOpen(w http.ResponseWriter, r *http.Request) {
	var req openRequest
	if r.Method != http.MethodPost || json.NewDecoder(io.LimitReader(r.Body, 64<<10)).Decode(&req) != nil {
		http.Error(w, "not something to open", http.StatusBadRequest)
		return
	}
	if err := s.open(req); err != nil {
		http.Error(w, err.Error(), http.StatusNotFound)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// open tells the window of a terminal to show a file or folder.
func (s *Server) open(req openRequest) error {
	if !filepath.IsAbs(req.Path) {
		return errors.New("not a whole path")
	}
	path := filepath.Clean(req.Path)
	st, err := os.Stat(path)
	if os.IsNotExist(err) {
		return fmt.Errorf("%s isn't there", path)
	}
	if err != nil {
		return err
	}
	if !st.IsDir() && !st.Mode().IsRegular() {
		return fmt.Errorf("%s isn't a plain file", path)
	}
	c := s.terms.window(req.Term)
	if c == nil {
		return errNoWindow
	}
	// reached through a link, it can still be one of the project's
	if real, err := filepath.EvalSymlinks(path); err == nil && !within(s.root, path) && within(s.root, real) {
		path = real
	}
	c.send(event{Event: "open", Data: map[string]any{"path": s.wirePath(path), "dir": st.IsDir()}})
	return nil
}

// window is the one that shows terminal id. A shell in tmux can have outlived the
// terminal it was started in: then it's the newest terminal's that has one.
func (ts *Terms) window(id int) *Conn {
	var any *Conn
	for _, t := range ts.all() {
		t.mu.Lock()
		c := t.owner
		t.mu.Unlock()
		if c != nil && t.id == id {
			return c
		}
		if c != nil {
			any = c
		}
	}
	return any
}

// offerOpen makes `open` and has the terminals find it.
func (s *Server) offerOpen(state string) {
	dirs := ownDirs(state)
	exe, err := os.Executable()
	if err == nil {
		err = linkOpen(filepath.Join(dirs[0], "bin"), exe)
	}
	if err != nil {
		log.Printf("no `open` in the terminals: %v", err)
		return
	}
	s.terms.openState, s.terms.openBin = state, filepath.Join(dirs[0], "bin")
}

// linkOpen makes bin/open lead to this program.
func linkOpen(bin, exe string) error {
	if err := os.Mkdir(bin, 0o700); err != nil && !os.IsExist(err) {
		return err
	}
	link := filepath.Join(bin, "open")
	if to, err := os.Readlink(link); err == nil && to == exe {
		return nil
	}
	// put in place whole: another project's daemon may be doing the same
	tmp := fmt.Sprintf("%s.%d", link, os.Getpid())
	if err := os.Symlink(exe, tmp); err != nil {
		return err
	}
	if err := os.Rename(tmp, link); err != nil {
		return errors.Join(err, os.Remove(tmp))
	}
	return nil
}

// withOpen adds to a shell's environment what makes `open` Raylith's: the folder it's in,
// first in PATH, and for bash a function too. Login scripts often set PATH anew
// (Debian's /etc/profile does), and bash takes functions from its environment.
func (ts *Terms) withOpen(env []string, id int) []string {
	if ts.openBin == "" {
		return env
	}
	path := ""
	env = slices.DeleteFunc(env, func(v string) bool {
		p, is := strings.CutPrefix(v, "PATH=")
		if is {
			path = p
		}
		return is
	})
	command := strings.ReplaceAll(filepath.Join(ts.openBin, "open"), "'", `'\''`)
	return append(env,
		"PATH="+mergePath(ts.openBin, path),
		"BASH_FUNC_open%%=() { '"+command+"' \"$@\"; }",
		openStateEnv+"="+ts.openState,
		openTermEnv+"="+strconv.Itoa(id),
	)
}

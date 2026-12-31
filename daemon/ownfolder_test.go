//go:build !windows

package main

import (
	"bufio"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

func ownState(t *testing.T) (base, state string) {
	t.Helper()
	base = filepath.Join(t.TempDir(), "ann")
	state = filepath.Join(base, "projects", "site", "daemon.json")
	os.MkdirAll(filepath.Dir(state), 0o755) // open, as a reset leaves them
	if err := privateFolder(state); err != nil {
		t.Fatal(err)
	}
	os.WriteFile(state, []byte("{}\n"), 0o600)
	return base, state
}

func perm(t *testing.T, path string) os.FileMode {
	t.Helper()
	st, err := os.Lstat(path)
	if err != nil {
		t.Fatal(err)
	}
	return st.Mode().Perm()
}

func TestOwnFolderGuard(t *testing.T) {
	base, state := ownState(t)
	exe := filepath.Join(base, "raylithd")
	os.WriteFile(exe, nil, 0o755)
	for _, d := range ownDirs(state) {
		if perm(t, d) != 0o700 {
			t.Fatalf("%s is %o", d, perm(t, d))
		}
	}
	if why := checkOwnFolder(state, exe); why != "" {
		t.Fatal(why)
	}

	// opened, but not all the way to the token: put back, and it goes on
	os.Chmod(base, 0o775)
	os.Chmod(state, 0o664)
	os.Chmod(exe, 0o775)
	if why := checkOwnFolder(state, exe); why != "" {
		t.Fatalf("stopped for nothing: %s", why)
	}
	if perm(t, base) != 0o700 || perm(t, state) != 0o600 || perm(t, exe) != 0o755 {
		t.Errorf("left open: %o %o %o", perm(t, base), perm(t, state), perm(t, exe))
	}

	// the whole way: closed again, but the token may have been read
	for _, d := range ownDirs(state) {
		os.Chmod(d, 0o775)
	}
	os.Chmod(state, 0o664)
	if why := checkOwnFolder(state, exe); !strings.Contains(why, "could read") {
		t.Errorf("went on with a token others could read: %q", why)
	}
	if perm(t, base) != 0o700 || perm(t, state) != 0o600 {
		t.Error("left open")
	}

	// a link in place of the folder, and the folder gone
	os.Rename(base, base+".was")
	os.Symlink(base+".was", base)
	if why := checkOwnFolder(state, exe); !strings.Contains(why, "link") {
		t.Errorf("followed a link: %q", why)
	}
	if err := privateFolder(state); err == nil {
		t.Error("started from a link")
	}
	os.Remove(base)
	if why := checkOwnFolder(state, exe); !strings.Contains(why, "was removed") {
		t.Errorf("%q", why)
	}
}

func TestSomebodyElsesFolder(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root owns /usr")
	}
	if _, err := closeToOthers("/usr", 0o022); err == nil || !strings.Contains(err.Error(), "belongs to root") {
		t.Errorf("%v", err)
	}
}

// Once a day a daemon goes through all of the login's projects, not only its own.
func TestTidyProjects(t *testing.T) {
	now, dir := time.Now(), t.TempDir()
	projects := filepath.Join(dir, "projects")
	long := now.Add(-staleDir - time.Hour)
	touch := func(path string) string {
		os.MkdirAll(filepath.Dir(path), 0o700)
		os.WriteFile(path, nil, 0o600)
		return path
	}
	kept := func(site string) string { return filepath.Join(dir, site, ".raylith", loginName()) }
	for _, name := range []string{"here", "old", "recent", "extra"} {
		folder := touch(filepath.Join(projects, name, "folder"))
		os.WriteFile(folder, []byte(filepath.Join(dir, name)+"\n"), 0o600)
	}
	touch(filepath.Join(projects, "extra", "somebody's.txt"))
	gone := []string{
		touch(filepath.Join(kept("old"), "attachments", long.UTC().Format(attachStamp), "a.txt")),
		touch(filepath.Join(kept("old"), "trash", long.Format(trashStamp), "a.txt")),
	}
	stay := []string{
		touch(filepath.Join(kept("old"), "attachments", "yours", "a.txt")),
		touch(filepath.Join(kept("recent"), "attachments", now.UTC().Format(attachStamp), "a.txt")),
		touch(filepath.Join(kept("recent"), "trash", now.Format(trashStamp), "a.txt")),
		touch(filepath.Join(dir, "old", ".raylith", "somebody", "attachments", long.UTC().Format(attachStamp), "a.txt")),
	}
	// a .raylith that leads somewhere else is left alone
	elsewhere := touch(filepath.Join(dir, "elsewhere", loginName(), "attachments", long.UTC().Format(attachStamp), "a.txt"))
	os.MkdirAll(filepath.Join(dir, "here"), 0o700)
	os.Symlink(filepath.Join(dir, "elsewhere"), filepath.Join(dir, "here", ".raylith"))
	stay = append(stay, elsewhere)
	for _, f := range []string{"here/folder", "old/folder", "extra/folder", "extra/somebody's.txt"} {
		os.Chtimes(filepath.Join(projects, f), long, long)
	}

	tidyProjects(projects, filepath.Join(projects, "here"), trashLimits{maxAge: 30 * 24 * time.Hour}, now)
	for name, want := range map[string]bool{"here": true, "old": false, "recent": true, "extra": true} {
		if _, err := os.Stat(filepath.Join(projects, name)); (err == nil) != want {
			t.Errorf("%s: %v", name, err)
		}
	}
	for _, f := range gone {
		if _, err := os.Stat(f); err == nil {
			t.Errorf("%s stayed", f)
		}
	}
	for _, f := range stay {
		if _, err := os.Stat(f); err != nil {
			t.Errorf("%s went", f)
		}
	}
}

// A real raylithd: the project's .raylith gets deletes, attachments and what was done, but
// nothing that matters, and when its token could have been read it stops and says why.
func TestRunsFromItsOwnFolder(t *testing.T) {
	dir, _ := filepath.EvalSymlinks(t.TempDir())
	base, root := filepath.Join(dir, "ann"), filepath.Join(dir, "site")
	bin, state := filepath.Join(base, "raylithd"), filepath.Join(base, "projects", "site", "daemon.json")
	os.MkdirAll(root, 0o755)
	os.WriteFile(filepath.Join(root, "a.txt"), []byte("a"), 0o644)
	// what an older version left, closed as it held the token
	site := filepath.Join(root, ".raylith")
	was := filepath.Join(site, "trash", time.Now().Format(trashStamp))
	os.MkdirAll(was, 0o700)
	os.Chmod(site, 0o700)
	os.WriteFile(filepath.Join(was, "older.txt"), nil, 0o600)
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	cmd := exec.Command(bin, "-root", root, "-state", state, "-claude", "no-claude", "-codex", "no-codex")
	cmd.Env = append(os.Environ(), "HOME="+dir, "SHELL=/bin/sh")
	out, _ := cmd.StdoutPipe()
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer cmd.Process.Kill()
	line, err := bufio.NewReader(out).ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	var ready struct{ Addr, Token string }
	json.Unmarshal([]byte(line), &ready)
	ws, _, err := websocket.DefaultDialer.Dial("ws://"+ready.Addr+"/ws?token="+ready.Token, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer ws.Close()
	changed := map[string]bool{} // what the window was told to show anew
	call := func(method string, params any) string {
		ws.WriteJSON(map[string]any{"id": 1, "method": method, "params": params})
		for {
			var r struct {
				ID    int
				Error string
				Data  struct{ Paths []string }
			}
			if err := ws.ReadJSON(&r); err != nil {
				t.Fatal(err)
			}
			for _, p := range r.Data.Paths {
				changed[p] = true
			}
			if r.ID == 1 {
				return r.Error
			}
		}
	}
	up := func(path string) string {
		return call("fs.upload", map[string]any{"path": path, "data": "aGk=", "done": true})
	}
	if e := up(".raylith/attachments/1/hi.txt"); e != "" {
		t.Fatal(e)
	}
	for _, bad := range []string{".raylith/daemon.json", ".raylith/attachments/../daemon.json", ".raylith/../../../raylithd"} {
		if up(bad) == "" {
			t.Errorf("wrote to %s", bad)
		}
	}
	if e := call("fs.trash", map[string]any{"paths": []string{"a.txt"}}); e != "" {
		t.Fatal(e)
	}
	kept := filepath.Join(site, loginName())
	if b, _ := os.ReadFile(filepath.Join(kept, "attachments", "1", "hi.txt")); string(b) != "hi" {
		t.Errorf("attachment: %q", b)
	}
	for _, f := range []string{"a.txt", "older.txt"} {
		if got, _ := filepath.Glob(filepath.Join(kept, "trash", "*", f)); len(got) != 1 {
			t.Errorf("%s in the trash: %v", f, got)
		}
	}
	names := map[string]bool{}
	entries, _ := os.ReadDir(site)
	for _, e := range entries {
		names[e.Name()] = true
	}
	if len(names) != 3 || !names[".gitignore"] || !names["README"] || !names[loginName()] {
		t.Errorf("in the project: %v", names)
	}
	if got := lines(t, root, loginName()); got != "connected\nattached hi.txt\ndeleted a.txt" {
		t.Errorf("activity: %s", got)
	}
	activity := ".raylith/" + loginName() + "/activity.log"
	for i := 0; i < 50 && !changed[activity]; i++ {
		time.Sleep(100 * time.Millisecond)
		call("info", nil)
	}
	if !changed[activity] {
		t.Errorf("the window wasn't told of the activity log: %v", changed)
	}
	for p := range changed {
		if strings.Contains(p, "/trash/") || strings.Contains(p, "/attachments/") {
			t.Errorf("the window was told of %s", p)
		}
	}
	trash, attachments := filepath.Join(kept, "trash"), filepath.Join(kept, "attachments")
	for path, want := range map[string]os.FileMode{site: 0o750, kept: 0o750, trash: 0o700, attachments: 0o700} {
		if got := perm(t, path); got != want {
			t.Errorf("%s is %o, not %o", path, got, want)
		}
	}

	// a reset of the project's permissions: your files are closed again, and it goes on
	filepath.Walk(root, func(p string, st os.FileInfo, err error) error { return os.Chmod(p, 0o775) })
	for i := 0; i < 50 && (perm(t, trash) != 0o700 || perm(t, attachments) != 0o700); i++ {
		time.Sleep(100 * time.Millisecond)
	}
	if perm(t, trash) != 0o700 || perm(t, attachments) != 0o700 {
		t.Errorf("left open: %o %o", perm(t, trash), perm(t, attachments))
	}
	if e := up(".raylith/attachments/2/hi.txt"); e != "" {
		t.Errorf("after a reset: %s", e)
	}

	// what a permission reset does
	filepath.Walk(base, func(p string, st os.FileInfo, err error) error { return os.Chmod(p, 0o775) })
	ws.SetReadDeadline(time.Now().Add(10 * time.Second))
	for err = nil; err == nil; {
		_, _, err = ws.ReadMessage()
	}
	if !strings.Contains(err.Error(), "could read Raylith's token") {
		t.Errorf("it didn't say why: %v", err)
	}
	if err := cmd.Wait(); err != nil {
		t.Errorf("exit: %v", err)
	}
	if _, err := os.Stat(state); !os.IsNotExist(err) {
		t.Error("left its token behind")
	}
}

// The README is the same everywhere: an old one is brought up to date, and a link in
// its place is replaced, not written through.
func TestSiteReadme(t *testing.T) {
	dir := t.TempDir()
	s := NewServer(filepath.Join(dir, "site"), "t", AgentConfig{})
	s.own = filepath.Join(dir, "own")
	site := filepath.Join(s.root, ".raylith")
	readme, mine := filepath.Join(site, "README"), filepath.Join(dir, "mine")
	os.MkdirAll(site, 0o750)
	os.WriteFile(mine, []byte("mine"), 0o600)
	for _, before := range []func() error{
		func() error { return nil },
		func() error { return os.WriteFile(readme, []byte("older"), 0o644) },
		func() error { os.Remove(readme); return os.Symlink(mine, readme) },
	} {
		if err := before(); err != nil {
			t.Fatal(err)
		}
		s.welcome()
		st, err := os.Lstat(readme)
		if b, _ := os.ReadFile(readme); err != nil || !st.Mode().IsRegular() || string(b) != siteReadme {
			t.Errorf("README: %v %q", err, b)
		}
	}
	if b, _ := os.ReadFile(mine); string(b) != "mine" {
		t.Errorf("wrote through a link: %q", b)
	}
}

// With the home folder as the project, both are the same .raylith: it stays closed.
func TestHomeAsProject(t *testing.T) {
	home := t.TempDir()
	base := filepath.Join(home, ".raylith")
	state := filepath.Join(base, "projects", "home", "daemon.json")
	if err := privateFolder(state); err != nil {
		t.Fatal(err)
	}
	s := NewServer(home, "t", AgentConfig{})
	s.own, s.kept = filepath.Dir(state), filepath.Join(base, loginName())
	s.activity = newActivityLog(home, loginName())
	s.welcome()
	s.activity.note("connected")
	if err := s.makeKept("trash"); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(base, "README")); err == nil || perm(t, base) != 0o700 {
		t.Errorf("treated as a site: %v %o", err, perm(t, base))
	}
}

// An older version used again after this one: its trash joins what's there already, and
// what can't be removed is said.
func TestAdoptMore(t *testing.T) {
	s := NewServer(t.TempDir(), "t", AgentConfig{})
	site := filepath.Join(s.root, ".raylith")
	s.own, s.kept = filepath.Join(s.root, "own"), filepath.Join(site, loginName())
	for _, f := range []string{"trash/1/a", "trash/2/b", "attachments/3/c", loginName() + "/trash/2/mine", "raylithd"} {
		path := filepath.Join(site, f)
		os.MkdirAll(filepath.Dir(path), 0o775)
		os.WriteFile(path, nil, 0o600)
	}
	s.adoptKept()
	for _, f := range []string{"trash/1/a", "trash/2/mine", "attachments/3/c"} {
		if _, err := os.Stat(filepath.Join(s.kept, f)); err != nil {
			t.Error(err)
		}
	}
	// the one whose name was taken is still where it was: nothing's lost
	if _, err := os.Stat(filepath.Join(site, "trash", "2", "b")); err != nil {
		t.Error(err)
	}
	if _, err := os.Stat(filepath.Join(site, "attachments")); !os.IsNotExist(err) {
		t.Errorf("attachments stayed: %v", err)
	}
	if perm(t, filepath.Join(s.kept, "trash")) != 0o700 {
		t.Error("the trash is open to others")
	}
	root, _ := os.OpenRoot(s.root)
	defer root.Close()
	if err := leftBehind(root); err == nil || !strings.Contains(err.Error(), "raylithd") {
		t.Errorf("said %v", err)
	}
}

// All that's Raylith's in the home folder is in ~/.raylith, the installer too.
func TestInstallerPlace(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	local, err := writeCodexInstaller(filepath.Join(home, "site", ".raylith"))
	if err != nil || local != filepath.Join(home, ".local", "share", "raylith", "install-codex.sh") {
		t.Fatalf("on your own computer: %s %v", local, err)
	}
	dropOldInstaller()
	if _, err := os.Stat(filepath.Dir(local)); !os.IsNotExist(err) {
		t.Errorf("left %s", filepath.Dir(local))
	}
	base := filepath.Join(home, ".raylith")
	os.MkdirAll(base, 0o700)
	if got, err := writeCodexInstaller(filepath.Join(base, "projects", "srv+site")); err != nil || got != filepath.Join(base, "install-codex.sh") {
		t.Errorf("on a host: %s %v", got, err)
	}
}

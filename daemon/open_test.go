package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

// asked waits for the event `open` or `attach` sends a window.
func (w *termWindow) asked(command string) (path string, dir bool) {
	w.t.Helper()
	said := ""
	for {
		var m struct {
			Event string
			Data  struct {
				Path, Data string
				Dir        bool
			}
		}
		w.ws.SetReadDeadline(time.Now().Add(10 * time.Second))
		if err := w.ws.ReadJSON(&m); err != nil {
			w.t.Fatalf("no %s: %v; the terminal shows %q", command, err, said)
		}
		b, _ := base64.StdEncoding.DecodeString(m.Data.Data)
		said += string(b)
		if m.Event == command {
			return m.Data.Path, m.Data.Dir
		}
	}
}

// A real raylithd, and what's typed in real shells of its.
func TestOpenInATerminal(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("hosts aren't Windows")
	}
	dir, _ := filepath.EvalSymlinks(t.TempDir())
	base, root, away := filepath.Join(dir, "it's home", ".raylith"), filepath.Join(dir, "site"), filepath.Join(dir, "tmp", "a project")
	bin, state := filepath.Join(base, "raylithd"), filepath.Join(base, "projects", "site", "daemon.json")
	for _, d := range []string{filepath.Join(root, "src"), away} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	os.WriteFile(filepath.Join(root, "src", "a.txt"), []byte("a"), 0o644)
	os.WriteFile(filepath.Join(away, "image1.jpg"), []byte("jpg"), 0o644)
	os.Symlink(filepath.Join(root, "src"), filepath.Join(dir, "way in"))
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	for _, shell := range []string{"bash", "zsh", "sh", "fish"} {
		sh, err := exec.LookPath(shell)
		if err != nil {
			continue
		}
		t.Run(shell, func(t *testing.T) {
			home := t.TempDir()
			// a login script that sets PATH anew, as Debian's does for sh and bash
			if shell == "bash" {
				os.WriteFile(filepath.Join(home, ".bash_profile"), []byte("PATH=/usr/bin:/bin\n"), 0o600)
			}
			// without one, zsh asks a new user how to set it up
			os.WriteFile(filepath.Join(home, ".zshrc"), []byte("# ann's\n"), 0o600)
			// and Ubuntu's may ask whether its folders for completion are safe
			os.WriteFile(filepath.Join(home, ".zshenv"), []byte("skip_global_compinit=1\n"), 0o600)
			cmd := exec.Command(bin, "-root", root, "-state", state, "-claude", "no-claude", "-codex", "no-codex")
			cmd.Env = append(os.Environ(), "HOME="+home, "SHELL="+sh)
			out, _ := cmd.StdoutPipe()
			if err := cmd.Start(); err != nil {
				t.Fatal(err)
			}
			defer func() { cmd.Process.Signal(os.Interrupt); cmd.Wait() }()
			line, err := bufio.NewReader(out).ReadString('\n')
			if err != nil {
				t.Fatal(err)
			}
			var ready struct{ Addr, Token string }
			json.Unmarshal([]byte(line), &ready)
			other, w := dialTerm(t, ready.Addr, ready.Token), dialTerm(t, ready.Addr, ready.Token)
			defer other.ws.Close()
			defer w.ws.Close()
			other.open()
			id := w.open()
			command, attach := "open", "attach"
			if shell == "sh" || shell == "zsh" && runtime.GOOS == "darwin" {
				// macOS and sh put their own PATH first: by its whole name it's the same
				command = `"$(dirname "$RAYLITH_STATE")/../../bin/open"`
				attach = `"$(dirname "$RAYLITH_STATE")/../../bin/attach"`
			}
			for _, c := range []struct {
				typed, path string
				dir         bool
			}{
				{"'" + filepath.Join(away, "image1.jpg") + "'", filepath.Join(away, "image1.jpg"), false},
				{"src/a.txt", "src/a.txt", false},
				{".", "", true},
				{"src", "src", true},
				{"'" + away + "'", away, true},
				{"'" + filepath.Join(dir, "way in", "a.txt") + "'", "src/a.txt", false},
			} {
				w.typed(id, command+" "+c.typed+"\r")
				if path, isDir := w.asked("open"); path != c.path || isDir != c.dir {
					t.Errorf("open %s opened %q (folder: %v)", c.typed, path, isDir)
				}
			}
			// the agent is told whole paths
			for typed, path := range map[string]string{
				"src/a.txt": filepath.Join(root, "src", "a.txt"), ".": root, "'" + filepath.Join(away, "image1.jpg") + "'": filepath.Join(away, "image1.jpg"),
			} {
				w.typed(id, attach+" "+typed+"\r")
				if got, _ := w.asked("attach"); got != path {
					t.Errorf("attach %s attached %q", typed, got)
				}
			}
			w.typed(id, attach+" gone.txt\r")
			w.until(id, "gone.txt isn't there")
			w.typed(id, command+" nowhere.txt\r")
			w.until(id, "nowhere.txt isn't there")
			if got := w.out[id]; strings.Contains(got, "not found") {
				t.Errorf("the shell says: %s", got)
			}
		})
	}
	if st, err := os.Stat(filepath.Join(base, "bin")); err != nil || st.Mode().Perm() != 0o700 {
		t.Errorf("bin: %v %v", st, err)
	}
}

func TestOpenAsksWhoMayAndWhat(t *testing.T) {
	s, dial := termServer(t)
	w := dial()
	id := w.open()
	addr := w.ws.RemoteAddr().String()
	ask := func(token, method, body string) int {
		req, _ := http.NewRequest(method, "http://"+addr+"/open?token="+token, strings.NewReader(body))
		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		return res.StatusCode
	}
	body, _ := json.Marshal(openRequest{Term: id, Path: s.root})
	for name, c := range map[string][4]string{
		"a wrong token": {"no", "POST", string(body), "401"}, "no post": {"tok", "GET", "", "400"}, "no json": {"tok", "POST", "x", "400"},
		"half a path": {"tok", "POST", `{"path":"a"}`, "404"}, "nothing there": {"tok", "POST", `{"path":"/no/where"}`, "404"},
		"a device": {"tok", "POST", `{"path":"/dev/null"}`, "404"}, "a folder": {"tok", "POST", string(body), "204"},
	} {
		if got := http.StatusText(ask(c[0], c[1], c[2])); got != map[string]string{"401": "Unauthorized", "400": "Bad Request", "404": "Not Found", "204": "No Content"}[c[3]] {
			t.Errorf("%s: %s, not %s", name, got, c[3])
		}
	}
	// a terminal that's gone: the window that's left. None: it says so.
	if c := s.terms.window(99); c == nil || c != s.terms.window(id) {
		t.Error("no window for a shell that outlived its terminal")
	}
	w.ws.Close()
	for i := 0; i < 100 && s.terms.window(id) != nil; i++ {
		time.Sleep(20 * time.Millisecond)
	}
	if err := s.open(openRequest{Term: id, Path: s.root}); err != errNoWindow {
		t.Errorf("with no window: %v", err)
	}
}

func TestFilesOutsideTheProject(t *testing.T) {
	away, _ := filepath.EvalSymlinks(t.TempDir())
	file := filepath.Join(away, "notes.txt")
	os.WriteFile(file, []byte("one"), 0o640)
	_, dial := termServer(t)
	w := dial()
	content := func() string {
		var r struct{ Content string }
		json.Unmarshal(w.call("fs.read", map[string]string{"path": file}), &r)
		return r.Content
	}
	if got := content(); got != "one" {
		t.Fatalf("read %q", got)
	}
	w.call("fs.write", map[string]string{"path": file, "content": "two"})
	if st, _ := os.Stat(file); content() != "two" || st.Mode().Perm() != 0o640 {
		t.Errorf("saved as %q, %v", content(), st.Mode())
	}
	for _, at := range []string{"../notes.txt", "a/../../notes.txt"} {
		if _, err := w.try("fs.read", map[string]string{"path": at}); err != "path outside project" {
			t.Errorf("%s: %q", at, err)
		}
	}
	// changed by something else: told, and nothing of what's beside it
	time.Sleep(400 * time.Millisecond)
	os.WriteFile(filepath.Join(away, "other.txt"), nil, 0o600)
	os.WriteFile(file, []byte("three"), 0o640)
	for told := false; !told; {
		var m struct {
			Event string
			Data  struct{ Paths []string }
		}
		w.ws.SetReadDeadline(time.Now().Add(10 * time.Second))
		if err := w.ws.ReadJSON(&m); err != nil {
			t.Fatalf("never told: %v", err)
		}
		for _, p := range m.Data.Paths {
			if strings.HasSuffix(p, "other.txt") {
				t.Errorf("told of %s", p)
			}
			told = told || p == filepath.ToSlash(file)
		}
	}
}

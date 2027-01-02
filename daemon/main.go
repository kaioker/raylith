// raylithd is the remote half of Raylith: a small daemon that runs next to your
// code and exposes files, terminals, git and a headless Claude Code agent over
// one token-protected WebSocket bound to 127.0.0.1.
//
// The Raylith app installs it in a folder of your account's own and starts it with -detach,
// so it outlives the SSH session: a Claude turn keeps running after you
// disconnect, and reconnecting picks up the conversation (see -state). It can
// also run tied to its parent (-exit-on-stdin-close), as the local sidecar does.
package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"
)

const protocolVersion = 3

func main() {
	if name := filepath.Base(os.Args[0]); slices.Contains(commands, name) {
		os.Exit(runCommand(name, os.Args[1:], os.Stderr)) // open.go
	}
	root := flag.String("root", ".", "project folder to serve")
	listen := flag.String("listen", "127.0.0.1:0", "address to listen on (keep it on 127.0.0.1)")
	claudeBin := flag.String("claude", "claude", "path to the claude CLI")
	codexBin := flag.String("codex", "codex-acp", "path to codex-acp, which runs Codex conversations")
	flag.StringVar(&ghBin, "gh", "gh", "path to the GitHub CLI (Publish to GitHub)")
	permMode := flag.String("permission-mode", "default", "claude permission mode: default, acceptEdits, plan, ...")
	model := flag.String("model", "", "claude model (empty = your Claude Code default)")
	allowAPIKey := flag.Bool("allow-api-key", false, "pass ANTHROPIC_API_KEY through to claude (bills the API instead of your subscription)")
	exitOnStdin := flag.Bool("exit-on-stdin-close", false, "exit when stdin closes (the local sidecar dies with the app)")
	token := flag.String("token", "", "auth token (random if empty)")
	stateFile := flag.String("state", "", "write {pid, addr, token, tag, busy} here (mode 0600) so the app can find and reuse this daemon; removed on exit")
	tag := flag.String("tag", "", "build id recorded in the state file (the app uses it to replace an outdated daemon)")
	idleExit := flag.Duration("idle-exit", 0, "exit after this long with no clients, no turn or terminal command running and no question waiting (0 = never; the app can change it live, 0 included); open conversations come back with the next daemon")
	detach := flag.Bool("detach", false, "start in the background, detached from this terminal/SSH session; prints the ready line and returns")
	flag.BoolVar(&keepClaudeVersions, "keep-claude-versions", false, "don't remove old Claude Code versions from ~/.local/share/claude/versions")
	trashDays := flag.Int("trash-days", 30, "remove deleted files from the trash for good after this many days (0 = never by age)")
	trashMB := flag.Int64("trash-mb", 200, "keep at most this many MB in the trash, not counting the last 24 hours (0 = no limit)")
	logFile := flag.String("log", "", "with -detach: file for the daemon's log (default: next to -state, else discarded)")
	flag.Parse()

	if *stateFile != "" {
		if err := privateFolder(*stateFile); err != nil {
			fatal(err)
		}
	}
	if *detach {
		runDetached(*logFile, *stateFile)
		return
	}

	log.SetOutput(os.Stderr)
	log.SetPrefix("raylithd: ")
	log.SetFlags(log.LstdFlags)
	adoptLoginPath() // ssh's non-interactive PATH usually can't find claude

	absRoot, err := filepath.Abs(*root)
	if err != nil {
		log.Fatal(err)
	}
	if real, err := filepath.EvalSymlinks(absRoot); err == nil {
		absRoot = real
	}
	if st, err := os.Stat(absRoot); err != nil || !st.IsDir() {
		log.Fatalf("root %q is not a folder", absRoot)
	}

	if *token == "" {
		b := make([]byte, 24)
		if _, err := rand.Read(b); err != nil {
			log.Fatal(err)
		}
		*token = hex.EncodeToString(b)
	}

	srv := NewServer(absRoot, *token, AgentConfig{
		Bin:         *claudeBin,
		CodexBin:    *codexBin,
		Mode:        *permMode,
		Model:       *model,
		AllowAPIKey: *allowAPIKey,
	})
	// the conversations the last daemon here had open, when it exited
	if *stateFile != "" {
		srv.own = filepath.Dir(*stateFile)
		srv.kept = filepath.Join(absRoot, ".raylith", loginName())
		srv.activity = newActivityLog(absRoot, loginName())
		srv.adoptKept()
		srv.welcome()
		dropOldInstaller()
		srv.offerOpen(*stateFile)
	}
	srv.openPath = filepath.Join(srv.own, "open.json")
	srv.agent.reopen(srv.openPath)
	go srv.agent.tidyConvs()
	if bin, err := findClaude(*claudeBin); err == nil {
		pruneClaudeSoon(bin) // old Claude Code versions are ~300 MB each
	}

	limits := trashLimits{maxAge: time.Duration(*trashDays) * 24 * time.Hour, maxBytes: *trashMB << 20}
	go (&trashGC{dir: filepath.Join(srv.kept, "trash"), limits: limits}).loop()
	if *stateFile != "" {
		go tidyOwnFolder(srv.own, limits)
	}

	ln, err := net.Listen("tcp", *listen)
	if err != nil {
		log.Fatal(err)
	}
	srv.state = stateInfo{path: *stateFile, Pid: os.Getpid(), Addr: ln.Addr().String(), Token: *token, Tag: *tag, Root: absRoot}
	srv.writeState()

	// The app reads exactly this one line from stdout to learn where to connect.
	ready, _ := json.Marshal(map[string]any{
		"raylithd": protocolVersion,
		"addr":     ln.Addr().String(),
		"token":    *token,
		"root":     absRoot,
		"pid":      os.Getpid(),
	})
	fmt.Println(string(ready))
	if os.Getenv("RAYLITHD_DETACHED") == "1" {
		// Our parent (raylithd -detach) has exited; nothing may write to its pipe now.
		if null, err := os.OpenFile(os.DevNull, os.O_WRONLY, 0); err == nil {
			os.Stdout = null
		}
	}

	var once sync.Once
	quit := func(why string) {
		once.Do(func() {
			log.Printf("exiting: %s", why)
			srv.Shutdown()
			os.Exit(0)
		})
	}
	if *stateFile != "" {
		go guardOwnFolder(*stateFile, srv.closeKept, func(why string) {
			srv.hangUp(why)
			quit(why)
		})
	}
	if *exitOnStdin {
		go func() {
			io.Copy(io.Discard, os.Stdin)
			quit("stdin closed")
		}()
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGTERM, os.Interrupt)
	go func() { quit(fmt.Sprint((<-sig).String())) }()
	if *idleExit > 0 {
		srv.setIdleExit(*idleExit)
	} else {
		srv.setIdleExit(never)
	}
	go srv.watchIdle(func(d time.Duration) { quit(fmt.Sprintf("idle for %s", d)) })

	log.Printf("serving %s on %s (pid %d)", absRoot, ln.Addr(), os.Getpid())
	if err := http.Serve(ln, srv); err != nil {
		log.Fatal(err)
	}
}

// runDetached re-runs this command without -detach in a new session (so a
// closing SSH connection or terminal can't take it down), relays its ready
// line, and returns.
func runDetached(logPath, statePath string) {
	exe, err := os.Executable()
	if err != nil {
		fatal(err)
	}
	args := []string{}
	for _, a := range os.Args[1:] {
		if a == "-detach" || a == "--detach" || strings.HasPrefix(a, "-detach=") || strings.HasPrefix(a, "--detach=") {
			continue
		}
		args = append(args, a)
	}
	if logPath == "" && statePath != "" {
		logPath = filepath.Join(filepath.Dir(statePath), "daemon.log")
	}
	var logOut *os.File
	if logPath != "" {
		trimLog(logPath, logMax, logKeep)
		if logOut, err = os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600); err != nil {
			fatal(err)
		}
	}
	cmd := exec.Command(exe, args...)
	cmd.Env = append(os.Environ(), "RAYLITHD_DETACHED=1")
	cmd.Stderr = logOut // nil = discarded
	cmd.SysProcAttr = detachAttr()
	out, err := cmd.StdoutPipe()
	if err != nil {
		fatal(err)
	}
	if err := cmd.Start(); err != nil {
		fatal(err)
	}
	line := make(chan string, 1)
	go func() {
		s := bufio.NewScanner(out)
		if s.Scan() {
			line <- s.Text()
		}
		close(line)
	}()
	select {
	case l, ok := <-line:
		if !ok {
			fatal(fmt.Errorf("raylithd exited before it was ready (see %s)", logPath))
		}
		fmt.Println(l)
	case <-time.After(20 * time.Second):
		cmd.Process.Kill()
		fatal(fmt.Errorf("raylithd did not start within 20s (see %s)", logPath))
	}
	cmd.Process.Release()
}

// trimLog keeps a log from growing without end: past max bytes, only its last
// keep bytes stay (from a line start).
func trimLog(path string, max, keep int64) {
	fi, err := os.Stat(path)
	if err != nil || fi.Size() <= max {
		return
	}
	b, err := os.ReadFile(path)
	if err != nil {
		return
	}
	tail := b[int64(len(b))-keep:]
	if i := bytes.IndexByte(tail, '\n'); i >= 0 {
		tail = tail[i+1:]
	}
	os.WriteFile(path, tail, 0o600)
}

func fatal(err error) {
	fmt.Fprintln(os.Stderr, "raylithd:", err)
	os.Exit(1)
}

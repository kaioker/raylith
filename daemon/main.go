// raylithd is the remote half of Raylith: a small daemon that runs next to your
// code and exposes files, terminals, git and a headless Claude Code agent over
// one token-protected WebSocket bound to 127.0.0.1.
//
// It is meant to be reached through an SSH tunnel (the Raylith app spawns
// `ssh -L ... host raylithd ...`), or run locally as a sidecar.
package main

import (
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
	"path/filepath"
)

const protocolVersion = 1

func main() {
	root := flag.String("root", ".", "project folder to serve")
	listen := flag.String("listen", "127.0.0.1:0", "address to listen on (keep it on 127.0.0.1)")
	claudeBin := flag.String("claude", "claude", "path to the claude CLI")
	permMode := flag.String("permission-mode", "default", "claude permission mode: default, acceptEdits, plan, ...")
	model := flag.String("model", "", "claude model (empty = your Claude Code default)")
	allowAPIKey := flag.Bool("allow-api-key", false, "pass ANTHROPIC_API_KEY through to claude (bills the API instead of your subscription)")
	exitOnStdin := flag.Bool("exit-on-stdin-close", false, "exit when stdin closes (set by the app so the daemon dies with its ssh session)")
	token := flag.String("token", "", "auth token (random if empty)")
	flag.Parse()

	log.SetOutput(os.Stderr)
	log.SetPrefix("raylithd: ")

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
		Mode:        *permMode,
		Model:       *model,
		AllowAPIKey: *allowAPIKey,
	})

	ln, err := net.Listen("tcp", *listen)
	if err != nil {
		log.Fatal(err)
	}

	// The app reads exactly this one line from stdout to learn where to connect.
	ready, _ := json.Marshal(map[string]any{
		"raylithd": protocolVersion,
		"addr":    ln.Addr().String(),
		"token":   *token,
		"root":    absRoot,
	})
	fmt.Println(string(ready))

	if *exitOnStdin {
		go func() {
			io.Copy(io.Discard, os.Stdin)
			log.Print("stdin closed, exiting")
			srv.Shutdown()
			os.Exit(0)
		}()
	}

	log.Printf("serving %s on %s", absRoot, ln.Addr())
	if err := http.Serve(ln, srv); err != nil {
		log.Fatal(err)
	}
}

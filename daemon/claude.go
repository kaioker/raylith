package main

// Claude Code itself on this host: is it installed and logged in (claude.status),
// and what does the plan have left plus which slash commands exist (claude.probe).
//
// claude.probe runs `/usage` in a throwaway headless claude. Local commands never
// reach the model, so it costs nothing, and its init message lists the slash
// commands before you've sent anything. --no-session-persistence keeps it out of
// your past conversations.

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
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

const (
	installUnix    = `curl -fsSL https://claude.ai/install.sh | bash || wget -qO- https://claude.ai/install.sh | bash`
	installWindows = `irm https://claude.ai/install.ps1 | iex`
)

type claudeStatus struct {
	Installed bool   `json:"installed"`
	Path      string `json:"path,omitempty"`
	Version   string `json:"version,omitempty"`
	LoggedIn  bool   `json:"loggedIn"`
	// "claude.ai" is your subscription; anything else (console, API key) bills the API
	AuthMethod   string `json:"authMethod,omitempty"`
	Subscription string `json:"subscription,omitempty"` // pro, max, team, ...
	InstallCmd   string `json:"installCmd"`             // to type into this host's shell
	LoginCmd     string `json:"loginCmd,omitempty"`
}

type limitWindow struct {
	Label  string `json:"label"`            // "Current week (all models)"
	Pct    int    `json:"pct"`              // used
	Resets string `json:"resets,omitempty"` // "Dec 21 at 9am (America/New_York)"
}

type claudeProbe struct {
	Commands     []string      `json:"commands"`
	TermCommands []string      `json:"termCommands"` // only work in Claude Code's own terminal UI
	Windows      []limitWindow `json:"windows"`
	Usage        string        `json:"usage"` // /usage's full text
	At           int64         `json:"at"`    // unix ms
}

type claudeInfo struct {
	mu     sync.Mutex
	probe  *claudeProbe
	limits json.RawMessage // last rate_limit_info from a turn
	codex  *codexLimits    // Codex's, as it last said (codexlimits.go)
}

func registerClaude(s *Server) {
	s.handlers["claude.status"] = func(c *Conn, _ json.RawMessage) (any, error) { return s.agent.claudeStatus(), nil }
	s.handlers["claude.probe"] = func(c *Conn, p json.RawMessage) (any, error) {
		var req struct {
			Fresh bool `json:"fresh"`
		}
		json.Unmarshal(p, &req)
		return s.agent.claudeProbe(req.Fresh)
	}
	s.handlers["claude.limits"] = func(c *Conn, _ json.RawMessage) (any, error) {
		s.agent.info.mu.Lock()
		defer s.agent.info.mu.Unlock()
		return s.agent.info.limits, nil
	}
}

func shellQuote(s string) string {
	if runtime.GOOS == "windows" {
		return "& '" + strings.ReplaceAll(s, "'", "''") + "'"
	}
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}

func (a *Agents) claudeStatus() claudeStatus {
	st := claudeStatus{InstallCmd: installUnix}
	if runtime.GOOS == "windows" {
		st.InstallCmd = installWindows
	}
	bin, err := findClaude(a.cfg.Bin)
	if err != nil {
		return st
	}
	st.Installed, st.Path = true, bin
	pruneClaudeSoon(bin)
	go a.suggests(bin) // known by the time a conversation starts
	st.LoginCmd = shellQuote(bin) + " auth login --claudeai"
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	if out, err := a.claudeCmd(ctx, bin, "--version").Output(); err == nil {
		st.Version = strings.TrimSpace(strings.TrimSuffix(strings.TrimSpace(string(out)), "(Claude Code)"))
	}
	out, _ := a.claudeCmd(ctx, bin, "auth", "status", "--json").Output() // exits 1 when logged out
	var auth struct {
		LoggedIn         bool   `json:"loggedIn"`
		AuthMethod       string `json:"authMethod"`
		SubscriptionType string `json:"subscriptionType"`
	}
	if json.Unmarshal(out, &auth) == nil {
		st.LoggedIn, st.AuthMethod, st.Subscription = auth.LoggedIn, auth.AuthMethod, auth.SubscriptionType
	}
	return st
}

var suggestMu sync.Mutex
var suggestsBy = map[string]bool{} // by the CLI's real path and age

// suggests says whether this Claude Code can suggest your next message. One that
// can't would refuse to start with the option, so its help is asked, once.
func (a *Agents) suggests(bin string) bool {
	key := bin
	if real, err := filepath.EvalSymlinks(bin); err == nil {
		key = real
	}
	if st, err := os.Stat(key); err == nil {
		key += st.ModTime().String()
	}
	suggestMu.Lock()
	defer suggestMu.Unlock()
	yes, known := suggestsBy[key]
	if !known {
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		out, err := a.claudeCmd(ctx, bin, "--help").Output()
		if err != nil {
			return false // asked again next time
		}
		yes = bytes.Contains(out, []byte("--prompt-suggestions"))
		suggestsBy[key] = yes
	}
	return yes
}

func (a *Agents) claudeCmd(ctx context.Context, bin string, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, bin, args...)
	cmd.Dir = a.srv.root
	cmd.Env = a.childEnv()
	hideWindow(cmd)
	return cmd
}

var probeMu sync.Mutex // one probe at a time; the rest wait and share its result

func (a *Agents) claudeProbe(fresh bool) (*claudeProbe, error) {
	probeMu.Lock()
	defer probeMu.Unlock()
	a.info.mu.Lock()
	cached := a.info.probe
	a.info.mu.Unlock()
	if cached != nil && (!fresh && time.Since(time.UnixMilli(cached.At)) < 5*time.Minute || time.Since(time.UnixMilli(cached.At)) < 10*time.Second) {
		return cached, nil
	}
	bin, err := findClaude(a.cfg.Bin)
	if err != nil {
		return nil, errors.New("claude is not installed on this host")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	cmd := a.claudeCmd(ctx, bin, "-p", "--input-format", "stream-json", "--output-format", "stream-json",
		"--verbose", "--no-session-persistence")
	in, _ := json.Marshal(map[string]any{"type": "user", "message": map[string]any{"role": "user", "content": "/usage"}})
	cmd.Stdin = strings.NewReader(string(in) + "\n")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	p := &claudeProbe{Commands: []string{}, TermCommands: []string{}, Windows: []limitWindow{}}
	sc := bufio.NewScanner(stdout)
	sc.Buffer(make([]byte, 1<<20), 16<<20)
	for sc.Scan() {
		var m struct {
			Type          string   `json:"type"`
			Subtype       string   `json:"subtype"`
			SlashCommands []string `json:"slash_commands"`
			TermCommands  []string `json:"terminal_slash_commands"`
			Message       struct {
				Content []struct {
					Type string `json:"type"`
					Text string `json:"text"`
				} `json:"content"`
			} `json:"message"`
		}
		if json.Unmarshal(sc.Bytes(), &m) != nil {
			continue
		}
		switch {
		case m.Type == "system" && m.Subtype == "init":
			if m.SlashCommands != nil {
				p.Commands = m.SlashCommands
			}
			if m.TermCommands != nil {
				p.TermCommands = m.TermCommands
			}
		case m.Type == "assistant":
			for _, c := range m.Message.Content {
				if c.Type == "text" {
					p.Usage += c.Text
				}
			}
		}
	}
	cmd.Wait()
	if len(p.Commands) == 0 && p.Usage == "" {
		return nil, errors.New("claude gave no answer (is it logged in?)")
	}
	p.Windows = parseUsage(p.Usage)
	p.At = time.Now().UnixMilli()
	a.info.mu.Lock()
	a.info.probe = p
	a.info.mu.Unlock()
	return p, nil
}

// "Current week (all models): 71% used · day 4 of 7 · resets Dec 21 at 9am (America/New_York)"
var usageLine = regexp.MustCompile(`^\s*([^:\n]+):\s*(\d+)% used(.*)$`)

func parseUsage(text string) []limitWindow {
	out := []limitWindow{}
	for _, line := range strings.Split(text, "\n") {
		m := usageLine.FindStringSubmatch(line)
		if m == nil {
			continue
		}
		pct, _ := strconv.Atoi(m[2])
		w := limitWindow{Label: strings.TrimSpace(m[1]), Pct: pct}
		for _, part := range strings.Split(m[3], "·") {
			if r, ok := strings.CutPrefix(strings.TrimSpace(part), "resets "); ok {
				w.Resets = r
			}
		}
		out = append(out, w)
	}
	return out
}

// noteLimits keeps the latest rate_limit_info from a turn and tells every window.
func (a *Agents) noteLimits(line []byte) {
	var m struct {
		Info json.RawMessage `json:"rate_limit_info"`
	}
	if json.Unmarshal(line, &m) != nil || len(m.Info) == 0 {
		return
	}
	a.info.mu.Lock()
	a.info.limits = m.Info
	a.info.mu.Unlock()
	a.srv.Broadcast("claude.limits", m.Info)
}

package main

// Codex's plan limits, for the status bar. codex-acp reports them through
// ACP's quota status (asked for when Codex starts, then pushed as they
// change). Before any Codex runs here, the last limits Codex wrote into its
// own session log on this host stand in for them.

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"log"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"
)

// codexLimits is what the app shows: the windows, and whether Codex is out.
type codexLimits struct {
	Windows   []limitWindow `json:"windows"`
	Exhausted bool          `json:"exhausted"`
	At        int64         `json:"at"`             // unix ms of the reading
	Plan      string        `json:"plan,omitempty"` // the ChatGPT plan: "plus", "pro"…
}

// quotaStatus is ACP's quota status (the parts used here).
type quotaStatus struct {
	Pools []struct {
		PoolID string `json:"poolId"`
		Label  string `json:"label"`
		State  string `json:"state"`
		Meters []struct {
			Label       string   `json:"label"`
			UsedPercent *float64 `json:"usedPercent"`
			ResetsAt    string   `json:"resetsAt"`
			Status      string   `json:"status"`
		} `json:"meters"`
	} `json:"pools"`
}

const (
	quotaAsk = 30 * time.Second
	// how many of Codex's newest session logs to look through, and how much of each
	rolloutFiles = 5
	rolloutTail  = 512 << 10
)

func registerCodexLimits(s *Server) {
	s.handlers["codex.limits"] = func(*Conn, json.RawMessage) (any, error) { return s.agent.codexLimitsNow(), nil }
	s.handlers["codex.limits.refresh"] = func(*Conn, json.RawMessage) (any, error) { return s.agent.refreshCodexLimits() }
}

// codexLimitsNow is the latest reading, or the one in Codex's own log; nil with neither.
func (a *Agents) codexLimitsNow() *codexLimits {
	a.info.mu.Lock()
	l := a.info.codex
	a.info.mu.Unlock()
	if l != nil {
		return l
	}
	l, err := rolloutLimits(codexHome())
	if err != nil {
		return nil
	}
	return l
}

// refreshCodexLimits asks a running Codex for its limits again, or reads its log again.
func (a *Agents) refreshCodexLimits() (*codexLimits, error) {
	for _, s := range a.all() {
		s.mu.Lock()
		conn, can := s.codex.conn, s.codex.canQuota
		s.mu.Unlock()
		if conn != nil && can {
			return a.askCodexLimits(conn)
		}
	}
	return rolloutLimits(codexHome())
}

// askCodexLimits asks Codex for its quota status and keeps the answer.
func (a *Agents) askCodexLimits(conn *acpConn) (*codexLimits, error) {
	raw, err := conn.call("quota/status", map[string]any{}, quotaAsk)
	if err != nil {
		return nil, err
	}
	return a.noteCodexQuota(raw)
}

// noteCodexQuota keeps a quota status from Codex and tells every window.
func (a *Agents) noteCodexQuota(raw json.RawMessage) (*codexLimits, error) {
	var q quotaStatus
	if err := json.Unmarshal(raw, &q); err != nil {
		return nil, err
	}
	l := quotaLimits(q, time.Now())
	a.info.mu.Lock()
	if prev := a.info.codex; prev != nil {
		l.Plan = prev.Plan
	}
	a.info.mu.Unlock()
	if l.Plan == "" {
		// the quota status doesn't name the plan; Codex's own log does
		if logged, err := rolloutLimits(codexHome()); err == nil {
			l.Plan = logged.Plan
		}
	}
	a.info.mu.Lock()
	a.info.codex = l
	a.info.mu.Unlock()
	a.srv.Broadcast("codex.limits", l)
	return l, nil
}

// quotaLimits turns a quota status into windows: each meter with a percentage.
func quotaLimits(q quotaStatus, now time.Time) *codexLimits {
	l := &codexLimits{Windows: []limitWindow{}, At: now.UnixMilli()}
	for _, p := range q.Pools {
		l.Exhausted = l.Exhausted || p.State == "exhausted"
		// the plan's own pool goes unnamed; any other (a model's own) says which
		prefix := ""
		if p.PoolID != "codex" && p.Label != "" {
			prefix = p.Label + " · "
		}
		for _, m := range p.Meters {
			if m.UsedPercent == nil {
				continue
			}
			resets := ""
			if t, err := time.Parse(time.RFC3339, m.ResetsAt); err == nil {
				resets = resetText(t, now)
			}
			l.Windows = append(l.Windows, limitWindow{Label: prefix + windowLabel(m.Label), Pct: pct(*m.UsedPercent), Resets: resets})
		}
	}
	return l
}

// windowLabel says codex-acp's "5h limit" as "5-hour limit".
func windowLabel(label string) string {
	if n, ok := strings.CutSuffix(label, "h limit"); ok && n != "" {
		return n + "-hour limit"
	}
	return label
}

func pct(used float64) int {
	return int(min(max(used, 0), 100) + 0.5)
}

// resetText says when a window resets in this host's time: "4:30pm", or "Dec 27 at 9am".
func resetText(t, now time.Time) string {
	t = t.Local()
	clock := strings.Replace(t.Format("3:04pm"), ":00", "", 1)
	if y, m, d := t.Date(); y == now.Year() && m == now.Month() && d == now.Day() {
		return clock
	}
	return t.Format("Jan 2") + " at " + clock
}

// ---- Codex's own log --------------------------------------------------------

func codexHome() string {
	if h := os.Getenv("CODEX_HOME"); h != "" {
		return h
	}
	home, _ := os.UserHomeDir()
	return filepath.Join(home, ".codex")
}

// rollout is one of Codex's session log lines that carries its limits.
type rollout struct {
	Timestamp string `json:"timestamp"`
	Payload   struct {
		RateLimits *struct {
			Primary   *rolloutWindow `json:"primary"`
			Secondary *rolloutWindow `json:"secondary"`
			PlanType  string         `json:"plan_type"`
		} `json:"rate_limits"`
	} `json:"payload"`
}

type rolloutWindow struct {
	UsedPercent   float64 `json:"used_percent"`
	WindowMinutes int     `json:"window_minutes"`
	ResetsAt      int64   `json:"resets_at"`
}

// rolloutLimits reads the limits Codex last wrote into one of its newest session logs.
func rolloutLimits(home string) (*codexLimits, error) {
	files := newestRollouts(filepath.Join(home, "sessions"), rolloutFiles)
	for _, f := range files {
		line, err := lastLimitsLine(f)
		if err != nil || line == nil {
			continue
		}
		var r rollout
		if json.Unmarshal(line, &r) != nil || r.Payload.RateLimits == nil {
			continue
		}
		return rolloutToLimits(r, time.Now()), nil
	}
	return nil, errors.New("Codex hasn't run on this host yet, so its limits aren't known")
}

func rolloutToLimits(r rollout, now time.Time) *codexLimits {
	l := &codexLimits{Windows: []limitWindow{}, At: now.UnixMilli(), Plan: r.Payload.RateLimits.PlanType}
	if t, err := time.Parse(time.RFC3339, r.Timestamp); err == nil {
		l.At = t.UnixMilli()
	}
	for _, w := range []*rolloutWindow{r.Payload.RateLimits.Primary, r.Payload.RateLimits.Secondary} {
		if w == nil || w.WindowMinutes <= 0 {
			continue
		}
		resets := time.Unix(w.ResetsAt, 0)
		used := w.UsedPercent
		if w.ResetsAt > 0 && resets.Before(now) {
			used = 0 // it has reset since
		}
		label := windowLabel(minutesLabel(w.WindowMinutes))
		text := ""
		if w.ResetsAt > 0 && resets.After(now) {
			text = resetText(resets, now)
		}
		l.Windows = append(l.Windows, limitWindow{Label: label, Pct: pct(used), Resets: text})
		l.Exhausted = l.Exhausted || pct(used) >= 100
	}
	return l
}

// minutesLabel names a window the way codex-acp does.
func minutesLabel(m int) string {
	switch {
	case m == 7*1440:
		return "Weekly limit"
	case m%1440 == 0:
		return strconv.Itoa(m/1440) + "d limit"
	case m%60 == 0:
		return strconv.Itoa(m/60) + "h limit"
	}
	return strconv.Itoa(m) + "m limit"
}

// newestRollouts finds Codex's newest session logs: sessions/YYYY/MM/DD/rollout-….jsonl.
func newestRollouts(dir string, want int) []string {
	out := []string{}
	var walk func(d string, depth int)
	walk = func(d string, depth int) {
		names := sortedDesc(d)
		for _, n := range names {
			if len(out) >= want {
				return
			}
			p := filepath.Join(d, n)
			if depth == 3 {
				if strings.HasPrefix(n, "rollout-") && strings.HasSuffix(n, ".jsonl") {
					out = append(out, p)
				}
				continue
			}
			walk(p, depth+1)
		}
	}
	walk(dir, 0)
	return out
}

// sortedDesc lists a folder's entries newest name first (bounded: a log folder, not a tree).
func sortedDesc(d string) []string {
	entries, err := os.ReadDir(d)
	if err != nil {
		return nil
	}
	names := make([]string, 0, len(entries))
	for _, e := range entries {
		names = append(names, e.Name())
	}
	sort.Sort(sort.Reverse(sort.StringSlice(names)))
	return names
}

// lastLimitsLine is the last line in the end of a log that carries rate limits.
func lastLimitsLine(path string) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	if st, err := f.Stat(); err == nil && st.Size() > rolloutTail {
		if _, err := f.Seek(st.Size()-rolloutTail, io.SeekStart); err != nil {
			return nil, err
		}
	}
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 0, 64<<10), rolloutTail)
	var last []byte
	for sc.Scan() {
		if b := sc.Bytes(); bytes.Contains(b, []byte(`"rate_limits":{`)) {
			last = append(last[:0], b...)
		}
	}
	if err := sc.Err(); err != nil {
		log.Printf("codex limits: reading %s: %v", path, err)
	}
	return last, nil
}

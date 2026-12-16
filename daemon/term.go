package main

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"runtime"
	"sync/atomic"

	"github.com/aymanbagabas/go-pty"
)

// Term is a real shell on a pseudo-terminal: openpty on macOS/Linux,
// ConPTY on Windows 10+. Terminals belong to the connection that opened them.
type Term struct {
	id  int
	pty pty.Pty
	cmd *pty.Cmd
}

var nextTermID atomic.Int64

func registerTerm(s *Server) {
	s.handlers["term.open"] = termOpen
	s.handlers["term.input"] = termInput
	s.handlers["term.resize"] = termResize
	s.handlers["term.close"] = termClose
}

func defaultShell() (string, []string) {
	if runtime.GOOS == "windows" {
		return "powershell.exe", []string{"-NoLogo"}
	}
	if sh := os.Getenv("SHELL"); sh != "" {
		return sh, []string{"-l"}
	}
	return "/bin/sh", nil
}

func termOpen(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ Cols, Rows int }](raw)
	if err != nil {
		return nil, err
	}
	pt, err := pty.New()
	if err != nil {
		return nil, err
	}
	if p.Cols > 0 && p.Rows > 0 {
		pt.Resize(p.Cols, p.Rows)
	}
	name, args := defaultShell()
	cmd := pt.Command(name, args...)
	cmd.Dir = c.srv.root
	cmd.Env = append(os.Environ(), "TERM=xterm-256color", "COLORTERM=truecolor")
	if err := cmd.Start(); err != nil {
		pt.Close()
		return nil, err
	}
	t := &Term{id: int(nextTermID.Add(1)), pty: pt, cmd: cmd}
	c.tmu.Lock()
	c.terms[t.id] = t
	c.tmu.Unlock()

	go func() {
		buf := make([]byte, 32<<10)
		for {
			n, err := pt.Read(buf)
			if n > 0 {
				c.send(event{Event: "term.data", Data: map[string]any{
					"id":   t.id,
					"data": base64.StdEncoding.EncodeToString(buf[:n]),
				}})
			}
			if err != nil {
				break
			}
		}
	}()
	go func() {
		cmd.Wait()
		c.tmu.Lock()
		delete(c.terms, t.id)
		c.tmu.Unlock()
		pt.Close()
		c.send(event{Event: "term.exit", Data: map[string]any{"id": t.id}})
	}()
	return map[string]any{"id": t.id}, nil
}

func (c *Conn) term(id int) (*Term, error) {
	c.tmu.Lock()
	defer c.tmu.Unlock()
	t, ok := c.terms[id]
	if !ok {
		return nil, errors.New("no such terminal")
	}
	return t, nil
}

func termInput(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		ID   int
		Data string
	}](raw)
	if err != nil {
		return nil, err
	}
	t, err := c.term(p.ID)
	if err != nil {
		return nil, err
	}
	b, err := base64.StdEncoding.DecodeString(p.Data)
	if err != nil {
		return nil, err
	}
	_, err = t.pty.Write(b)
	return nil, err
}

func termResize(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ID, Cols, Rows int }](raw)
	if err != nil {
		return nil, err
	}
	t, err := c.term(p.ID)
	if err != nil {
		return nil, err
	}
	return nil, t.pty.Resize(p.Cols, p.Rows)
}

func termClose(c *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct{ ID int }](raw)
	if err != nil {
		return nil, err
	}
	t, err := c.term(p.ID)
	if err != nil {
		return nil, err
	}
	t.kill()
	return nil, nil
}

func (t *Term) kill() {
	if t.cmd.Process != nil {
		t.cmd.Process.Kill()
	}
	t.pty.Close()
}

func (c *Conn) closeTerms() {
	c.tmu.Lock()
	terms := c.terms
	c.terms = map[int]*Term{}
	c.tmu.Unlock()
	for _, t := range terms {
		t.kill()
	}
}

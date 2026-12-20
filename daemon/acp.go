package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"os/exec"
	"sync"
	"time"
)

// A small client for the Agent Client Protocol (agentclientprotocol.com):
// JSON-RPC 2.0, one message per line, over the agent's stdin and stdout.
//
// Everything the agent sends (replies, notifications, its own requests) is
// handled on one goroutine in the order it arrived, so a turn's last words are
// always handled before the reply that ends the turn. Callers must not wait for
// a reply while holding a lock the handler takes.

type acpMsg struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
	Error  *acpError       `json:"error,omitempty"`
}

type acpError struct {
	Code    int             `json:"code"`
	Message string          `json:"message"`
	Data    json.RawMessage `json:"data,omitempty"`
}

func (e *acpError) Error() string {
	var detail string
	if json.Unmarshal(e.Data, &detail) == nil && detail != "" && detail != e.Message {
		return e.Message + ": " + detail
	}
	return e.Message
}

// acpHandler receives what the agent sends on its own: notifications and requests.
type acpHandler interface {
	notify(method string, params json.RawMessage)
	request(id json.RawMessage, method string, params json.RawMessage)
}

type acpConn struct {
	cmd     *exec.Cmd
	stderr  *tailBuffer
	handler acpHandler

	wmu sync.Mutex // one message written at a time
	w   io.WriteCloser

	mu     sync.Mutex
	next   int64
	waits  map[int64]func(json.RawMessage, error)
	closed bool
}

// acpQueue is how many unhandled messages may wait before reading pauses.
const acpQueue = 4096

// startACP runs the agent in dir and starts handling what it sends; onExit
// runs once it has exited and everything it sent has been handled.
func startACP(bin string, dir string, env []string, h acpHandler, onExit func(*acpConn, error)) (*acpConn, error) {
	cmd := exec.Command(bin)
	cmd.Dir = dir
	cmd.Env = env
	hideWindow(cmd)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	c := &acpConn{cmd: cmd, stderr: &tailBuffer{max: 8 << 10}, handler: h, w: stdin, waits: map[int64]func(json.RawMessage, error){}}
	cmd.Stderr = c.stderr
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	q := make(chan acpMsg, acpQueue)
	go c.read(stdout, q)
	go c.dispatch(q, h, onExit)
	return c, nil
}

func (c *acpConn) read(r io.Reader, q chan<- acpMsg) {
	defer close(q)
	br := bufio.NewReaderSize(r, 1<<20)
	for {
		line, err := br.ReadBytes('\n')
		if line = bytes.TrimSpace(line); len(line) > 0 {
			var m acpMsg
			if jerr := json.Unmarshal(line, &m); jerr != nil {
				log.Printf("acp: not JSON-RPC: %.200s", line)
			} else {
				q <- m
			}
		}
		if err != nil {
			return
		}
	}
}

func (c *acpConn) dispatch(q <-chan acpMsg, h acpHandler, onExit func(*acpConn, error)) {
	for m := range q {
		switch {
		case m.Method != "" && len(m.ID) > 0:
			h.request(m.ID, m.Method, m.Params)
		case m.Method != "":
			h.notify(m.Method, m.Params)
		default:
			c.deliver(m)
		}
	}
	err := c.cmd.Wait()
	c.fail("the agent stopped")
	onExit(c, err)
}

// deliver hands a reply to whoever asked.
func (c *acpConn) deliver(m acpMsg) {
	var id int64
	if json.Unmarshal(m.ID, &id) != nil {
		return
	}
	c.mu.Lock()
	cb, ok := c.waits[id]
	delete(c.waits, id)
	c.mu.Unlock()
	if !ok {
		return
	}
	if m.Error != nil {
		cb(nil, m.Error)
		return
	}
	cb(m.Result, nil)
}

// fail answers every unanswered request with reason; nothing more can be sent.
func (c *acpConn) fail(reason string) {
	c.mu.Lock()
	c.closed = true
	waits := c.waits
	c.waits = map[int64]func(json.RawMessage, error){}
	c.mu.Unlock()
	for _, cb := range waits {
		cb(nil, errors.New(reason))
	}
}

func (c *acpConn) send(v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	c.wmu.Lock()
	defer c.wmu.Unlock()
	_, err = c.w.Write(append(b, '\n'))
	return err
}

// start sends a request; cb gets the reply on the handling goroutine.
func (c *acpConn) start(method string, params any, cb func(json.RawMessage, error)) error {
	c.mu.Lock()
	if c.closed {
		c.mu.Unlock()
		return errors.New("the agent isn't running")
	}
	c.next++
	id := c.next
	c.waits[id] = cb
	c.mu.Unlock()
	err := c.send(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params})
	if err != nil {
		c.mu.Lock()
		delete(c.waits, id)
		c.mu.Unlock()
	}
	return err
}

// call sends a request and waits for its reply.
func (c *acpConn) call(method string, params any, timeout time.Duration) (json.RawMessage, error) {
	type reply struct {
		r   json.RawMessage
		err error
	}
	ch := make(chan reply, 1)
	if err := c.start(method, params, func(r json.RawMessage, err error) { ch <- reply{r, err} }); err != nil {
		return nil, err
	}
	select {
	case r := <-ch:
		return r.r, r.err
	case <-time.After(timeout):
		return nil, fmt.Errorf("the agent didn't answer %s in time", method)
	}
}

func (c *acpConn) notify(method string, params any) error {
	return c.send(map[string]any{"jsonrpc": "2.0", "method": method, "params": params})
}

func (c *acpConn) reply(id json.RawMessage, result any) error {
	return c.send(map[string]any{"jsonrpc": "2.0", "id": id, "result": result})
}

func (c *acpConn) replyError(id json.RawMessage, code int, msg string) error {
	return c.send(map[string]any{"jsonrpc": "2.0", "id": id, "error": map[string]any{"code": code, "message": msg}})
}

// close ends the agent; onExit still runs.
func (c *acpConn) close() {
	c.w.Close()
	if c.cmd.Process != nil {
		c.cmd.Process.Kill()
	}
}

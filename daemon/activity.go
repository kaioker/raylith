package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
)

// <project>/.raylith/<login>/activity.log on a host: what was done to the project
// through Raylith, a line each, for whoever looks after it. Only that: how raylithd
// itself is doing is in its own log, in ~/.raylith. It names files, never what's in
// them, and never says what a command or a message was, as those can hold passwords.
//
// The project's owner can change it, so it's a record and not proof.
type activityLog struct {
	root, file string // the project, and the log's path in it

	mu     sync.Mutex
	failed bool // said so in the daemon's log
}

// deeds is what a conversation's agent did in the turn it's in (guarded by activityLog.mu).
type deeds struct {
	asked    map[string]deed // tools it asked for, by id, until they're done
	said     map[string]bool // the lines written this turn
	commands int
}

type deed struct{ verb, path string } // verb "" is a command

const (
	activityStamp = "2006-01-02 15:04:05"
	activityMax   = 512 << 10 // the log is cut when it passes this
	activityKeep  = 256 << 10
	maxAsked      = 1000 // tools an agent has going at once, at the very most
	maxNamed      = 50   // files named one by one, for one thing you did
)

func newActivityLog(root, login string) *activityLog {
	return &activityLog{root: root, file: filepath.Join(".raylith", login, "activity.log")}
}

// note writes one line: what was done, to what. A nil log (your own computer) has none.
func (a *activityLog) note(what string, names ...string) {
	if a == nil {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	a.writeLocked(what, names...)
}

func (a *activityLog) writeLocked(what string, names ...string) {
	var b strings.Builder
	b.WriteString(time.Now().Format(activityStamp) + "  " + what)
	for i, n := range names {
		if i > 0 {
			b.WriteString(" ->")
		}
		b.WriteString(" " + plainName(n))
	}
	err := a.append(b.String() + "\n")
	if err != nil && !a.failed {
		log.Printf("%s: %v (what's done in the project isn't being written down)", a.file, err)
	}
	a.failed = err != nil
}

// append opens the log anew each time, so one that was removed comes back, and through
// os.Root, so that nothing put in its place leads out of the project.
func (a *activityLog) append(line string) error {
	root, err := os.OpenRoot(a.root)
	if err != nil {
		return err
	}
	defer root.Close()
	if err := makeSite(root); err != nil {
		return err
	}
	if err := shareDir(root, filepath.Dir(a.file), 0o750); err != nil {
		return err
	}
	was, err := root.Lstat(a.file)
	if err == nil && !was.Mode().IsRegular() {
		return errors.New("isn't a plain file")
	}
	made := os.IsNotExist(err)
	f, err := root.OpenFile(a.file, os.O_CREATE|os.O_APPEND|os.O_RDWR, 0o640)
	if err != nil {
		return err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return err
	}
	if !made && !os.SameFile(was, st) || links(st) > 1 {
		return errors.New("was replaced")
	}
	if made {
		if of, err := root.Stat("."); err == nil {
			root.Lchown(a.file, -1, groupOf(of)) // may not be ours to give: then it's our own group's
		}
	}
	if st.Size() > activityMax {
		if err := cutLog(f, st.Size(), activityKeep); err != nil {
			return err
		}
	}
	_, err = f.WriteString(line)
	return err
}

// cutLog keeps the last keep bytes of an open log, from the start of a line.
func cutLog(f *os.File, size, keep int64) error {
	tail := make([]byte, keep)
	n, err := f.ReadAt(tail, size-keep)
	if err != nil && err != io.EOF {
		return err
	}
	tail = tail[:n]
	if i := bytes.IndexByte(tail, '\n'); i >= 0 {
		tail = tail[i+1:]
	}
	if err := f.Truncate(0); err != nil {
		return err
	}
	_, err = f.Write(tail)
	return err
}

// plainName is a file's name as it goes in the log: quoted if it could pass for
// something else (a line break, say).
func plainName(name string) string {
	name = filepath.ToSlash(name)
	if q := strconv.Quote(name); q != `"`+name+`"` || strings.Contains(name, " -> ") {
		return q
	}
	return name
}

// did notes a call from the app that worked, or as much of it as did.
func (a *activityLog) did(method string, params json.RawMessage, result any) {
	if a == nil {
		return
	}
	var p struct {
		Path, From, To string
		Paths          []string
		Done           bool
		Repo           string
	}
	res, _ := result.(map[string]any)
	list := func(what, key string) {
		names, _ := res[key].([]string)
		for i, n := range names {
			if i == maxNamed {
				a.note(fmt.Sprintf("%s %d more", what, len(names)-i))
				return
			}
			a.note(what, n)
		}
	}
	if !strings.HasPrefix(method, "fs.") && !strings.HasPrefix(method, "git.") && method != "agent.send" {
		return
	}
	json.Unmarshal(params, &p)
	if filepath.IsAbs(p.Path) || filepath.IsAbs(p.From) {
		return // a file outside the project: no business of its log
	}
	switch method {
	case "fs.write":
		a.note("saved", p.Path)
	case "fs.create":
		a.note("created", p.Path)
	case "fs.mkdir":
		a.note("made folder", p.Path)
	case "fs.rename":
		a.note("renamed", p.From, p.To)
	case "fs.duplicate":
		list("made copy", "made")
	case "fs.trash":
		list("deleted", "moved")
	case "fs.upload":
		if name, attached := strings.CutPrefix(p.Path, ".raylith/attachments/"); p.Done && attached {
			a.note("attached", filepath.Base(name))
		} else if p.Done {
			a.note("uploaded", p.Path)
		}
	case "git.revert":
		a.note("undid changes in", p.Path)
	case "git.commitChanges":
		hash, _ := res["hash"].(string)
		a.note(fmt.Sprintf("committed %s as %s%s", count(len(p.Paths), "file"), hash, inFolder(p.Repo)))
		if to, ok := res["pushed"].(string); ok {
			a.note("pushed"+inFolder(p.Repo)+" to", to)
		}
	case "git.push":
		to, _ := res["pushed"].(string)
		a.note("pushed"+inFolder(p.Repo)+" to", to)
	case "git.publish":
		a.note("published the project's git repository" + inFolder(p.Repo))
	case "git.addRemote":
		a.note("added a git remote" + inFolder(p.Repo)) // its address can hold a password
	case "agent.send":
		a.note("sent the agent a message")
	}
}

// inFolder is which of the project's repositories something was done to, if not its own.
func inFolder(repo string) string {
	if repo == "" {
		return ""
	}
	return " in " + plainName(repo)
}

func count(n int, what string) string {
	if n == 1 {
		return "1 " + what
	}
	return fmt.Sprintf("%d %ss", n, what)
}

// agentDid follows an agent's messages for what it does to the project: each file it
// changed, once a turn, and at the turn's end how many commands it ran. A tool that
// failed, or that you didn't allow, did nothing.
func (a *activityLog) agentDid(d *deeds, agent, kind string, line []byte) {
	if a == nil || kind != "assistant" && kind != "user" && kind != "result" {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if kind == "result" {
		if d.commands > 0 {
			a.writeLocked(fmt.Sprintf("%s ran %s", agent, count(d.commands, "command")))
		}
		*d = deeds{}
		return
	}
	var m struct {
		Message struct{ Content json.RawMessage }
	}
	var blocks []struct {
		Type, ID, Name string
		ToolUseID      string `json:"tool_use_id"`
		IsError        bool   `json:"is_error"`
		Input          json.RawMessage
	}
	if json.Unmarshal(line, &m) != nil || json.Unmarshal(m.Message.Content, &blocks) != nil {
		return // plain text, mostly
	}
	for _, b := range blocks {
		switch b.Type {
		case "tool_use":
			if what, ok := deedOf(b.Name, b.Input); ok && len(d.asked) < maxAsked {
				if d.asked == nil {
					d.asked = map[string]deed{}
				}
				d.asked[b.ID] = what
			}
		case "tool_result":
			what, ok := d.asked[b.ToolUseID]
			delete(d.asked, b.ToolUseID)
			if ok && what.verb == "" {
				d.commands++ // one that failed may still have changed something
			} else if ok && !b.IsError {
				a.agentChanged(d, agent, what)
			}
		}
	}
}

// deedOf is what a tool does to the project, if it's one that changes it.
func deedOf(tool string, input json.RawMessage) (deed, bool) {
	var in struct {
		File     string `json:"file_path"`
		Notebook string `json:"notebook_path"`
	}
	switch tool {
	case "Bash", "PowerShell":
		return deed{}, true
	case "Write", "Edit", "MultiEdit", "NotebookEdit", "Delete", "Move":
		json.Unmarshal(input, &in)
	default:
		return deed{}, false
	}
	verb := map[string]string{"Delete": "deleted", "Move": "moved"}[tool]
	if verb == "" {
		verb = "changed"
	}
	return deed{verb, in.File + in.Notebook}, true
}

func (a *activityLog) agentChanged(d *deeds, agent string, what deed) {
	path := what.path
	if !filepath.IsAbs(path) {
		path = filepath.Join(a.root, path)
	}
	name, err := filepath.Rel(a.root, path)
	if what.path == "" || err != nil || !within(a.root, path) {
		name = "" // which one isn't this project's to know
	}
	if key := what.verb + " " + name; d.said[key] {
		return
	} else if d.said == nil {
		d.said = map[string]bool{key: true}
	} else {
		d.said[key] = true
	}
	if name == "" {
		a.writeLocked(agent + " " + what.verb + " a file outside this project")
		return
	}
	a.writeLocked(agent+" "+what.verb, name)
}

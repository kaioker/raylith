package main

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

// What a terminal printed, for the window that takes it over: the bytes
// themselves, with the size the terminal had at the time, so playing them back
// into a new screen gives the same one.
type termHistory struct {
	segs  []termSeg
	bytes int
	cut   bool         // some of the start is gone
	modes map[int]bool // what the part that's gone had switched on and off (DEC private modes)
}

type termSeg struct {
	cols, rows int
	data       []byte
}

const (
	termKeep  = 512 << 10 // about the 5000 lines the app keeps
	termSlack = 64 << 10  // trimmed once it's this much over
)

var privateMode = regexp.MustCompile(`\x1b\[\?([0-9;]+)([hl])`)

// resize: what's printed from here on is for this size.
func (h *termHistory) resize(cols, rows int) {
	if n := len(h.segs); n > 0 {
		last := &h.segs[n-1]
		if last.cols == cols && last.rows == rows {
			return
		}
		if len(last.data) == 0 {
			last.cols, last.rows = cols, rows
			return
		}
	}
	h.segs = append(h.segs, termSeg{cols: cols, rows: rows})
}

func (h *termHistory) size() (cols, rows int) {
	if len(h.segs) == 0 {
		return 0, 0
	}
	last := h.segs[len(h.segs)-1]
	return last.cols, last.rows
}

func (h *termHistory) add(b []byte) {
	if len(h.segs) == 0 {
		h.segs = append(h.segs, termSeg{})
	}
	last := &h.segs[len(h.segs)-1]
	last.data = append(last.data, b...)
	h.bytes += len(b)
	if h.bytes > termKeep+termSlack {
		h.trim(h.bytes - termKeep)
	}
}

// trim drops n bytes or a little more from the start: up to a new line or an
// escape sequence, so what's left doesn't begin in the middle of one.
func (h *termHistory) trim(n int) {
	h.cut = true
	for n > 0 {
		s := &h.segs[0]
		if n >= len(s.data) && len(h.segs) > 1 {
			n -= len(s.data)
			h.drop(s.data)
			h.segs = h.segs[1:]
			continue
		}
		n = min(n, len(s.data))
		if i := bytes.IndexAny(s.data[n:], "\n\x1b"); i < 0 {
			n = len(s.data)
		} else if n += i; s.data[n] == '\n' {
			n++
		}
		h.drop(s.data[:n])
		s.data = bytes.Clone(s.data[n:]) // lets go of the old array
		return
	}
}

// clear forgets all of it but the modes it's in.
func (h *termHistory) clear() {
	for _, s := range h.segs {
		h.drop(s.data)
	}
	cols, rows := h.size()
	h.segs, h.cut = []termSeg{{cols: cols, rows: rows}}, true
}

// drop notes the modes the bytes going away had set: a full-screen program's
// other screen, a hidden cursor, bracketed paste.
func (h *termHistory) drop(b []byte) {
	h.bytes -= len(b)
	for _, m := range privateMode.FindAllSubmatch(b, -1) {
		for _, one := range strings.Split(string(m[1]), ";") {
			if mode, err := strconv.Atoi(one); err == nil {
				if h.modes == nil {
					h.modes = map[int]bool{}
				}
				h.modes[mode] = m[2][0] == 'h'
			}
		}
	}
}

// before is what puts a new screen in the modes the start had left it in.
func (h *termHistory) before() []byte {
	modes := make([]int, 0, len(h.modes))
	for m := range h.modes {
		modes = append(modes, m)
	}
	sort.Ints(modes)
	var b bytes.Buffer
	for _, m := range modes {
		usual := m == 7 || m == 25 // on from the start: wrapping, the cursor
		if on := h.modes[m]; on && !usual {
			fmt.Fprintf(&b, "\x1b[?%dh", m)
		} else if !on && usual {
			fmt.Fprintf(&b, "\x1b[?%dl", m)
		}
	}
	return b.Bytes()
}

func (h *termHistory) replay() []map[string]any {
	out := make([]map[string]any, 0, len(h.segs))
	for i, s := range h.segs {
		data := s.data
		if i == 0 {
			data = append(h.before(), data...)
		}
		out = append(out, map[string]any{"cols": s.cols, "rows": s.rows, "data": base64.StdEncoding.EncodeToString(data)})
	}
	return out
}

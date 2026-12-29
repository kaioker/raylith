//go:build !windows

package main

import (
	"github.com/aymanbagabas/go-pty"
	"golang.org/x/sys/unix"
)

// foregroundGroup is the process group that has the terminal: the shell's own
// while it waits at its prompt.
func foregroundGroup(p pty.Pty) (int, bool) {
	u, ok := p.(pty.UnixPty)
	if !ok {
		return 0, false
	}
	group := 0
	err := u.Control(func(fd uintptr) {
		if g, err := unix.IoctlGetInt(int(fd), unix.TIOCGPGRP); err == nil {
			group = g
		}
	})
	_ = err // closed: nobody has it
	return group, true
}

// endGroup asks a command (and what it started) to stop, or kills it.
func endGroup(group int, kill bool) {
	sig := unix.SIGTERM
	if kill {
		sig = unix.SIGKILL
	}
	unix.Kill(-group, sig)
}

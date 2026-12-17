//go:build !windows

package main

import "syscall"

// detachAttr starts the child in its own session: no controlling terminal, and
// not in the SSH session's process group, so hang-ups don't reach it.
func detachAttr() *syscall.SysProcAttr { return &syscall.SysProcAttr{Setsid: true} }

//go:build darwin || linux

package main

import (
	"syscall"
	"testing"
)

func TestFileLimitIsOneTheSystemKeeps(t *testing.T) {
	got := raiseFileLimit()
	var lim syscall.Rlimit
	if err := syscall.Getrlimit(syscall.RLIMIT_NOFILE, &lim); err != nil {
		t.Fatal(err)
	}
	if got > lim.Cur || got > processFiles() {
		t.Fatalf("%d files, but the system gives %d of %d", got, processFiles(), lim.Cur)
	}
}

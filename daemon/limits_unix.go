//go:build darwin || linux

package main

import (
	"runtime"
	"syscall"
)

// raiseFileLimit lifts the soft open-file limit toward the hard one (the
// default soft limit on macOS is 256) and returns the limit in effect.
func raiseFileLimit() uint64 {
	var lim syscall.Rlimit
	if err := syscall.Getrlimit(syscall.RLIMIT_NOFILE, &lim); err != nil {
		return 256
	}
	want := lim.Max
	if runtime.GOOS == "darwin" && want > 24576 {
		want = 24576 // macOS refuses more than kern.maxfilesperproc
	}
	if want > lim.Cur {
		old := lim.Cur
		lim.Cur = want
		if syscall.Setrlimit(syscall.RLIMIT_NOFILE, &lim) != nil {
			lim.Cur = 10240 // OPEN_MAX
			if syscall.Setrlimit(syscall.RLIMIT_NOFILE, &lim) != nil {
				lim.Cur = old
			}
		}
	}
	return lim.Cur
}

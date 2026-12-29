//go:build darwin || linux

package main

import "syscall"

// raiseFileLimit lifts the soft open-file limit toward the hard one (the
// default soft limit on macOS is 256) and returns the limit in effect.
func raiseFileLimit() uint64 {
	var lim syscall.Rlimit
	if err := syscall.Getrlimit(syscall.RLIMIT_NOFILE, &lim); err != nil {
		return 256
	}
	want := min(lim.Max, processFiles())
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
	return min(lim.Cur, processFiles())
}

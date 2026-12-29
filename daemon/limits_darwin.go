package main

import "syscall"

// processFiles is the most files one process gets to open. macOS lets a shell set
// a far higher limit than that: watching up to it left none to accept a window with.
func processFiles() uint64 {
	if n, err := syscall.SysctlUint32("kern.maxfilesperproc"); err == nil && n > 0 {
		return uint64(n)
	}
	return 10240 // OPEN_MAX
}

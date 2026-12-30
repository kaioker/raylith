package main

import (
	"os"
	"syscall"
)

func ownerOf(st os.FileInfo) (owner, group string, created int64) {
	if d, ok := st.Sys().(*syscall.Win32FileAttributeData); ok {
		created = d.CreationTime.Nanoseconds() / 1e6
	}
	return
}

// isOurs: a profile's folders are the account's own.
func isOurs(os.FileInfo) bool { return true }

func groupOf(os.FileInfo) int  { return -1 }
func links(os.FileInfo) uint64 { return 1 }

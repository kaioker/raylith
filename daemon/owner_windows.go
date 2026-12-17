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

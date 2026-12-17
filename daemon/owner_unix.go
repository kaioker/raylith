//go:build !windows

package main

import (
	"os"
	"os/user"
	"strconv"
	"syscall"
)

// ownerOf returns a file's owner, group and (where the OS records one) birth time.
func ownerOf(st os.FileInfo) (owner, group string, created int64) {
	sys, ok := st.Sys().(*syscall.Stat_t)
	if !ok {
		return
	}
	owner, group = strconv.Itoa(int(sys.Uid)), strconv.Itoa(int(sys.Gid))
	if u, err := user.LookupId(owner); err == nil {
		owner = u.Username
	}
	if g, err := user.LookupGroupId(group); err == nil {
		group = g.Name
	}
	return owner, group, birthTime(sys)
}

package main

import "syscall"

func birthTime(st *syscall.Stat_t) int64 {
	return st.Birthtimespec.Sec*1000 + st.Birthtimespec.Nsec/1e6
}

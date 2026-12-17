//go:build !darwin && !windows

package main

import "syscall"

// Linux's plain stat has no birth time.
func birthTime(*syscall.Stat_t) int64 { return 0 }

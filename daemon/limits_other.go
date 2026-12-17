//go:build !darwin && !linux && !windows

package main

// raiseFileLimit: the BSDs start with a generous limit; leave it be.
func raiseFileLimit() uint64 { return 4096 }

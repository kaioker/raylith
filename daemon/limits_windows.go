package main

// raiseFileLimit: Windows has no per-process descriptor limit worth raising.
func raiseFileLimit() uint64 { return 1 << 20 }

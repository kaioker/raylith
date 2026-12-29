package main

import "github.com/aymanbagabas/go-pty"

// Windows has no foreground group to ask for.
func foregroundGroup(pty.Pty) (int, bool) { return 0, false }

func endGroup(int, bool) {}

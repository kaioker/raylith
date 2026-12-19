package main

import (
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"testing"
	"time"
)

// addTrash makes one delete's folder, `age` before now, holding `size` bytes.
func addTrash(t *testing.T, dir string, now time.Time, age time.Duration, size int) string {
	t.Helper()
	name := now.Add(-age).Format(trashStamp)
	sub := filepath.Join(dir, name, "src")
	if err := os.MkdirAll(sub, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(sub, "f"), make([]byte, size), 0o644); err != nil {
		t.Fatal(err)
	}
	return name
}

func exists(path string) bool {
	_, err := os.Lstat(path)
	return err == nil
}

func TestTrashGC(t *testing.T) {
	const day = 24 * time.Hour
	dir := filepath.Join(t.TempDir(), "trash")
	now := time.Date(2026, 12, 19, 12, 0, 0, 0, time.Local)
	addTrash(t, dir, now, time.Hour, 9000) // huge, but from today: kept, not counted
	addTrash(t, dir, now, 2*day, 400)
	big := addTrash(t, dir, now, 3*day, 5000) // doesn't fit
	addTrash(t, dir, now, 4*day, 500)         // older, but still fits
	old := addTrash(t, dir, now, 31*day, 1)
	if err := os.MkdirAll(filepath.Join(dir, "my notes"), 0o755); err != nil {
		t.Fatal(err)
	}

	g := &trashGC{dir: dir, limits: trashLimits{maxAge: 30 * day, maxBytes: 1000}}
	if got, want := g.run(now), []string{big, old}; !reflect.DeepEqual(got, want) {
		t.Fatalf("removed %v, want %v", got, want)
	}
	if left, err := os.ReadDir(dir); err != nil || len(left) != 4 {
		t.Fatalf("%d left (%v), want 4", len(left), err)
	}
	if again := g.run(now); again != nil {
		t.Fatalf("a second run removed %v", again)
	}
	off := &trashGC{dir: dir}
	if got := off.run(now.Add(365 * day)); got != nil {
		t.Fatalf("no limits, but removed %v", got)
	}
}

func TestTrashGCStaysInside(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("links and read-only folders work differently")
	}
	tmp, now := t.TempDir(), time.Now()
	outside := filepath.Join(tmp, "outside")
	name := addTrash(t, outside, now, 99*24*time.Hour, 10)
	limits := trashLimits{maxAge: time.Hour}

	// a link inside a delete, next to a read-only folder: the link goes, its target stays
	dir := filepath.Join(tmp, "trash")
	batch := filepath.Join(dir, addTrash(t, dir, now, 50*24*time.Hour, 10))
	if err := os.Symlink(outside, filepath.Join(batch, "link")); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(filepath.Join(batch, "src"), 0o555); err != nil {
		t.Fatal(err)
	}
	(&trashGC{dir: dir, limits: limits}).run(now)
	if exists(batch) {
		t.Fatal("the read-only folder is still there")
	}

	// the trash folder itself is a link: hands off
	link := filepath.Join(tmp, "linked")
	if err := os.Symlink(outside, link); err != nil {
		t.Fatal(err)
	}
	(&trashGC{dir: link, limits: limits}).run(now)
	if !exists(filepath.Join(outside, name, "src", "f")) {
		t.Fatal("removed files outside the trash")
	}
}

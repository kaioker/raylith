package main

import (
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// <project>/.raylith on a host: shows that Raylith is used on the project, and has what
// belongs to the project, on its disk: a README that's the same everywhere, and a folder
// for each login that used it.
//
//	<login>/activity.log   what it did to the project through Raylith (activity.go)
//	<login>/trash/         files it deleted in Raylith (fsTrash, trashgc.go)
//	<login>/attachments/   files it attached to conversations
//
// Whoever may use the project can read the README and the logs; trash and attachments
// are that login's alone. Nothing here is run or trusted, as the project's owner and permissions can be
// reset by others; that's all in ~/.raylith (ownfolder.go).

const (
	attachAge   = 90 * 24 * time.Hour // attached files (copies of yours) go after this long
	attachStamp = "20060102-150405"   // the name of one attachment's folder, UTC (the app's attach.rs)
)

const siteReadme = `Raylith (an editor) is used on this project. There's a folder here for each
login that used it, with:

  activity.log   what they did to the project through Raylith: files changed, by them
                 or by an agent, and how many commands an agent ran. What's typed in
                 a terminal isn't in it.
  trash/         files they deleted in Raylith, for up to 30 days
  attachments/   files they attached to conversations, for up to 90 days

Whoever may use the project can read the log; trash and attachments are private.

Nothing runs from here. Raylith's helper, with a log of its own, is in the home folder
of each login: ~/.raylith

This folder can be deleted when nobody needs what's in it.
`

// loginName is this account's name, as the name of its folder in a project.
func loginName() string {
	name := ""
	if u, err := user.Current(); err == nil {
		name = u.Username
	}
	if name == "" || strings.HasPrefix(name, ".") || strings.Trim(name, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-") != "" {
		return "user-" + strconv.Itoa(os.Getuid())
	}
	return name
}

// private are the folders in <login>/ that only this account may open.
var private = []string{"trash", "attachments"}

// makeKept makes one of them.
func (s *Server) makeKept(name string) error {
	if s.kept == filepath.Join(s.root, ".raylith") { // on your own computer
		return ensureRaylithDir(s.kept)
	}
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return err
	}
	defer root.Close()
	if err := makeSite(root); err != nil {
		return err
	}
	login := filepath.Join(".raylith", filepath.Base(s.kept))
	if err := shareDir(root, login, 0o750); err != nil {
		return err
	}
	dir := filepath.Join(login, name)
	if err := root.Mkdir(dir, 0o700); err != nil && !os.IsExist(err) {
		return err
	}
	if err := realDir(root, dir); err != nil {
		return err
	}
	_, err = s.closeKept()
	return err
}

// closeKept closes them to other accounts and returns the permissions those had. One
// that a reset gave to the site's account can't be, and is used as long as it lets us.
func (s *Server) closeKept() (fs.FileMode, error) {
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return 0, err
	}
	defer root.Close()
	var had fs.FileMode
	for _, name := range private {
		dir := filepath.Join(".raylith", filepath.Base(s.kept), name)
		st, err := root.Lstat(dir)
		if err != nil || !st.IsDir() || !isOurs(st) || st.Mode().Perm()&0o077 == 0 {
			continue // most often: there's none yet
		}
		had |= st.Mode().Perm() & 0o077
		if err := root.Chmod(dir, 0o700); err != nil {
			return had, err
		}
	}
	return had, nil
}

// makeSite makes a project's .raylith. It's all done through os.Root: the project may
// belong to an account that could swap a folder for a link while we're at it.
func makeSite(root *os.Root) error {
	if err := shareDir(root, ".raylith", 0o770); err != nil {
		return err
	}
	f, err := root.OpenFile(filepath.Join(".raylith", ".gitignore"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
	if os.IsExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	_, err = f.WriteString("*\n") // never a change in your repo
	return errors.Join(err, f.Close())
}

func realDir(root *os.Root, name string) error {
	st, err := root.Lstat(name)
	if err == nil && !st.IsDir() {
		err = fmt.Errorf("%s isn't a folder", filepath.Join(root.Name(), name))
	}
	return err
}

// shareDir makes a folder for whoever may use the project, with the permissions in most
// that the project has too. Never for everybody: a web server may be serving it.
func shareDir(root *os.Root, name string, most fs.FileMode) error {
	err := root.Mkdir(name, 0o700)
	if os.IsExist(err) {
		return realDir(root, name)
	}
	if err != nil {
		return err
	}
	return openTo(root, name, most)
}

func openTo(root *os.Root, name string, most fs.FileMode) error {
	of, err := root.Stat(".")
	if err != nil {
		return err
	}
	mode := of.Mode().Perm()&most | 0o700
	if root.Lchown(name, -1, groupOf(of)) != nil {
		mode &^= 0o020 // a group we aren't in: ours may look, no more
	}
	return root.Chmod(name, mode)
}

// welcome brings the README up to date, and lets the others who may use the project
// see into a .raylith that an older version closed because it held the token. Not in
// the home folder: there it's Raylith's own, with a README of its own.
func (s *Server) welcome() {
	if within(filepath.Join(s.root, ".raylith"), s.own) {
		return
	}
	root, err := os.OpenRoot(s.root)
	if err == nil {
		defer root.Close()
		err = makeSite(root)
	}
	if err == nil {
		err = errors.Join(openSite(root), writeReadme(root), leftBehind(root))
	}
	if err != nil {
		log.Printf("%s: %v", filepath.Join(s.root, ".raylith"), err)
	}
}

func openSite(root *os.Root) error {
	for _, name := range []string{"daemon.json", "raylithd", "trash", "attachments"} {
		if _, err := root.Lstat(filepath.Join(".raylith", name)); !os.IsNotExist(err) {
			return nil // something private is still there
		}
	}
	st, err := root.Lstat(".raylith")
	if err != nil || !isOurs(st) || st.Mode().Perm() != 0o700 {
		return err
	}
	return openTo(root, ".raylith", 0o770)
}

func writeReadme(root *os.Root) error {
	path := filepath.Join(".raylith", "README")
	if st, err := root.Lstat(path); err == nil && st.Mode().IsRegular() && st.Size() == int64(len(siteReadme)) {
		if b, err := root.ReadFile(path); err == nil && string(b) == siteReadme {
			return nil
		}
	}
	// a new file in its place, so nothing's written through what's there
	tmp := filepath.Join(".raylith", ".README-"+randID())
	f, err := root.OpenFile(tmp, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	_, err = f.WriteString(siteReadme)
	if err = errors.Join(err, f.Close()); err == nil {
		err = root.Rename(tmp, path)
	}
	if err != nil {
		root.Remove(tmp)
	}
	return err
}

// adoptKept moves what versions up to 26.53.18 had in trash and attachments at the top
// of the project's .raylith into this login's.
func (s *Server) adoptKept() {
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return // said when it's needed
	}
	defer root.Close()
	for _, name := range private {
		from := filepath.Join(".raylith", name)
		if realDir(root, from) != nil {
			continue
		}
		if err := s.adopt(root, from, name); err != nil {
			log.Printf("moving %s: %v", from, err)
		}
	}
}

func (s *Server) adopt(root *os.Root, from, name string) error {
	if err := s.makeKept(name); err != nil {
		return err
	}
	entries, err := fs.ReadDir(root.FS(), filepath.ToSlash(from))
	if err != nil {
		return err
	}
	to := filepath.Join(".raylith", filepath.Base(s.kept), name)
	for _, e := range entries {
		if _, err := root.Lstat(filepath.Join(to, e.Name())); err == nil {
			continue
		}
		if err := root.Rename(filepath.Join(from, e.Name()), filepath.Join(to, e.Name())); err != nil {
			return err
		}
	}
	return root.Remove(from)
}

// leftBehind are an older version's files that this login wasn't allowed to remove.
func leftBehind(root *os.Root) error {
	var left []string
	for _, name := range []string{"raylithd", "raylithd.new", "version", "daemon.json", "daemon.log", "open.json"} {
		if _, err := root.Lstat(filepath.Join(".raylith", name)); err == nil {
			left = append(left, name)
		}
	}
	if left == nil {
		return nil
	}
	return fmt.Errorf("an older Raylith left %s there: not ours to remove, or one of its helpers still runs", strings.Join(left, ", "))
}

// tidyKept removes this login's old deletes and attachments in the project at root.
func tidyKept(root string, trash trashLimits, now time.Time) {
	kept := filepath.Join(root, ".raylith", loginName())
	for _, dir := range []string{filepath.Dir(kept), kept} { // neither may lead elsewhere
		if st, err := os.Lstat(dir); !filepath.IsAbs(root) || err != nil || !st.IsDir() {
			return
		}
	}
	(&trashGC{dir: filepath.Join(kept, "trash"), limits: trash}).run(now)
	dropOldAttachments(filepath.Join(kept, "attachments"), now)
}

// dropOldAttachments removes what was attached more than attachAge before now. Only
// folders named as the app names them are considered.
func dropOldAttachments(dir string, now time.Time) {
	if st, err := os.Lstat(dir); err != nil || st.Mode()&fs.ModeType != fs.ModeDir {
		return // usually: nothing was ever attached
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		log.Printf("attachments: %v", err)
		return
	}
	for _, e := range entries {
		at, err := time.Parse(attachStamp, e.Name())
		if err != nil || !e.IsDir() || now.Sub(at) < attachAge {
			continue
		}
		if err := removeTree(filepath.Join(dir, e.Name())); err != nil {
			log.Printf("attachments: couldn't remove %s: %v", e.Name(), err)
		}
	}
}

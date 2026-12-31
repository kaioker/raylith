package main

// fs.bytes reads a file a piece at a time, for what isn't text: pictures to
// show, and videos, sound and documents to open in the app made for them.

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// the most one piece may hold, and what a piece is when nobody says
const (
	maxBytesPiece  = 4 << 20
	bytesPieceSize = 1 << 20
)

type bytesPiece struct {
	Data string `json:"data"` // base64
	Size int64  `json:"size"` // the whole file's
	EOF  bool   `json:"eof"`  // nothing after this piece
}

func registerFSBytes(s *Server) {
	s.handlers["fs.bytes"] = s.fsBytes
	s.handlers["agent.picture"] = agentPicture
}

// pictures are the kinds of file agent.picture reads.
var pictures = []string{".png", ".apng", ".jpg", ".jpeg", ".jfif", ".gif", ".webp", ".svg", ".bmp", ".tif", ".tiff", ".ico"}

// agentPicture reads a picture outside the project, a piece at a time like fs.bytes:
// agents look at ones in /tmp, and Codex saves those it draws in its own folder.
// Pictures only, by their whole path; fs.bytes keeps to the project.
func agentPicture(_ *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Path   string
		Offset int64
		Length int
	}](raw)
	if err != nil {
		return nil, err
	}
	if !filepath.IsAbs(p.Path) || !slices.Contains(pictures, strings.ToLower(filepath.Ext(p.Path))) {
		return nil, errors.New("not the path of a picture")
	}
	return pieceOf(p.Path, p.Offset, p.Length)
}

func (s *Server) fsBytes(_ *Conn, raw json.RawMessage) (any, error) {
	p, err := decode[struct {
		Path   string
		Offset int64
		Length int
	}](raw)
	if err != nil {
		return nil, err
	}
	abs, err := s.resolve(p.Path)
	if err != nil {
		return nil, err
	}
	return pieceOf(abs, p.Offset, p.Length)
}

// pieceOf is readPiece with what was asked for held to what's allowed.
func pieceOf(abs string, offset int64, n int) (*bytesPiece, error) {
	if offset < 0 {
		return nil, errors.New("offset before the start of the file")
	}
	if n <= 0 || n > maxBytesPiece {
		n = bytesPieceSize
	}
	// opening a pipe would wait for whoever writes to it
	if st, err := os.Stat(abs); err != nil {
		return nil, err
	} else if !st.Mode().IsRegular() && !st.IsDir() {
		return nil, errors.New("that isn't a plain file")
	}
	return readPiece(abs, offset, n)
}

// readPiece reads up to n bytes of a file from offset.
func readPiece(abs string, offset int64, n int) (*bytesPiece, error) {
	f, err := os.Open(abs)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if st.IsDir() {
		return nil, errors.New("that's a folder")
	}
	buf := make([]byte, n)
	got, err := f.ReadAt(buf, offset)
	if err != nil && !errors.Is(err, io.EOF) {
		return nil, err
	}
	return &bytesPiece{
		Data: base64.StdEncoding.EncodeToString(buf[:got]),
		Size: st.Size(),
		EOF:  offset+int64(got) >= st.Size(),
	}, nil
}

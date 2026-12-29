package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// A long conversation over a slow link takes longer than a stalled client is
// given; as long as it keeps arriving, the daemon keeps sending.
func TestSendToASlowClient(t *testing.T) {
	defer func(d time.Duration) { writeStall = d }(writeStall)
	writeStall = 300 * time.Millisecond
	size := 24 << 20
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ws, err := upgrader.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer ws.Close()
		(&Conn{ws: ws}).send(response{ID: 1, Result: strings.Repeat("x", size)})
	}))
	defer srv.Close()
	ws, _, err := websocket.DefaultDialer.Dial("ws"+strings.TrimPrefix(srv.URL, "http"), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer ws.Close()
	_, r, err := ws.NextReader()
	if err != nil {
		t.Fatal(err)
	}
	start, got := time.Now(), 0
	buf := make([]byte, 1<<20)
	for {
		n, err := io.ReadFull(r, buf)
		got += n
		if err == io.EOF || err == io.ErrUnexpectedEOF && got > size {
			break
		}
		if err != nil {
			t.Fatalf("hung up after %d MB: %v", got>>20, err)
		}
		time.Sleep(40 * time.Millisecond)
	}
	if got < size || time.Since(start) < 2*writeStall {
		t.Fatalf("got %d bytes in %v", got, time.Since(start))
	}
}

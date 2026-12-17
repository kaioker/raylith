package main

import "testing"

func TestParseUsage(t *testing.T) {
	text := "You are currently using your subscription to power your Claude Code usage\n\n" +
		"Current session: 12% used · resets 3pm (America/New_York)\n" +
		"Current week (all models): 71% used · day 4 of 7 · resets Dec 21 at 9am (America/New_York)\n" +
		"Current week (Fable): 6% used · resets Dec 21 at 9am (America/New_York)\n\n" +
		"Last 24h · 412 requests · 7 sessions\n  93%  Start fresh when you switch tasks · run /clear\n"
	w := parseUsage(text)
	if len(w) != 3 {
		t.Fatalf("got %d windows: %+v", len(w), w)
	}
	if w[1].Label != "Current week (all models)" || w[1].Pct != 71 || w[1].Resets != "Dec 21 at 9am (America/New_York)" {
		t.Fatalf("week: %+v", w[1])
	}
	if w[0].Label != "Current session" || w[0].Pct != 12 || w[0].Resets != "3pm (America/New_York)" {
		t.Fatalf("session: %+v", w[0])
	}
}

#!/usr/bin/perl
# Writes the guide (docs/guide/*.html) from scripts/site/guide/*.html: see README.md here.
# Each source has "title:" and "about:" lines, then --- and the page's own HTML. In it:
#   [[⇧ ⌘ A|Ctrl Shift A]]   keys, on a Mac and elsewhere; [[Enter]] where they're the same
#   <h2 id="x" data-also="undo restore">   words the search also finds that section by
#   [[shot NAME|what it shows]]   docs/assets/NAME.webp
# It fails on a link, a section or a picture that isn't there.
use strict;
use warnings;
use utf8;
use open qw(:std :encoding(UTF-8));
use FindBin;

my $src = "$FindBin::Bin/guide";
my $docs = "$FindBin::Bin/../../docs";
my @order = (
    ["Start here", qw(index why start)],
    ["Every day", qw(servers agent switching conversations files terminal git)],
    ["Good to know", qw(leaving on-your-server window shortcuts help)],
);
my @names = map { my (undef, @n) = @$_; @n } @order;
my %page = map { $_ => load($_) } @names;
my $wrong = 0;

for my $i (0 .. $#names) {
    my $name = $names[$i];
    my $html = whole($name, $i ? $names[$i - 1] : undef, $names[$i + 1]);
    check($name, $html);
    open my $out, ">", "$docs/guide/$name.html" or die "$name: $!";
    print $out $html;
    close $out or die "$name: $!";
}
exit 1 if $wrong;
print "wrote " . @names . " pages\n";

sub load {
    my ($name) = @_;
    open my $in, "<", "$src/$name.html" or die "$src/$name.html: $!";
    my $text = do { local $/; <$in> };
    my ($head, $body) = split /^---\n/m, $text, 2;
    my ($title) = $head =~ /^title: (.+)$/m or die "$name has no title";
    my ($about) = $head =~ /^about: (.+)$/m or die "$name has no about";
    $body =~ s{\[\[shot ([\w-]+)\|([^\]]+)\]\]}{'<img class="shot" src="../assets/' . $1 . '.webp" ' . size_of($1) . qq{ loading="lazy" alt="$2">}}ge;
    $body =~ s{\[\[([^\]|]+)\|([^\]]+)\]\]}{'<span class="mac">' . keys_of($1) . '</span><span class="pc">' . keys_of($2) . '</span>'}ge;
    $body =~ s{\[\[([^\]]+)\]\]}{keys_of($1)}ge;
    my @sections;
    push @sections, [$1, $2] while $body =~ m{<h2 id="([\w-]+)"[^>]*>(.+?)</h2>}g;
    return { title => $title, about => $about, body => $body, sections => \@sections };
}

# A WebP picture's width and height, from its first bytes, so the page keeps room for it.
sub size_of {
    my ($name) = @_;
    open my $in, "<:raw", "$docs/assets/$name.webp" or die "$name.webp: $!";
    read($in, my $b, 30) == 30 or die "$name.webp is cut short";
    my $kind = substr $b, 12, 4;
    my ($w, $h) = $kind eq "VP8X" ? map { 1 + unpack "V", substr($b, $_, 3) . "\0" } 24, 27
        : $kind eq "VP8 " ? map { $_ & 0x3fff } unpack "vv", substr($b, 26, 4)
        : die "$name.webp: $kind isn't a kind this knows";
    return qq{width="$w" height="$h"};
}

sub keys_of { return join "", map { $_ eq "–" ? $_ : "<kbd>$_</kbd>" } split / /, $_[0] }

sub sidebar {
    my ($here) = @_;
    my $out = "";
    for my $group (@order) {
        my ($label, @in) = @$group;
        $out .= "      <h2>$label</h2>\n      <ul>\n";
        for my $n (@in) {
            my $on = $n eq $here;
            $out .= qq{        <li><a href="$n.html"} . ($on ? ' aria-current="page"' : "") . qq{>$page{$n}{title}</a>};
            if ($on && $n ne "index") {
                $out .= "\n          <ol>" . join("", map { qq{<li><a href="#$_->[0]">$_->[1]</a></li>} } @{ $page{$n}{sections} }) . "</ol>";
            }
            $out .= "</li>\n";
        }
        $out .= "      </ul>\n";
    }
    return $out;
}

sub whole {
    my ($name, $before, $after) = @_;
    my $p = $page{$name};
    my $title = $name eq "index" ? "The Raylith guide" : "$p->{title} · The Raylith guide";
    my $side = sidebar($name);
    my $turn = join "\n      ",
        $before ? qq{<a rel="prev" href="$before.html"><span>Before this</span>$page{$before}{title}</a>} : "<span></span>",
        $after ? qq{<a rel="next" href="$after.html"><span>Next</span>$page{$after}{title}</a>} : "<span></span>";
    my $url = "https://kaioker.github.io/raylith/guide/" . ($name eq "index" ? "" : "$name.html");
    return <<"HTML";
<!doctype html>
<!-- Made by scripts/site/guide.pl from scripts/site/guide/$name.html: change that one. -->
<html lang="en" data-server="cedar">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>$title</title>
  <meta name="description" content="$p->{about}">
  <meta name="theme-color" content="#272727">
  <meta property="og:type" content="article">
  <meta property="og:title" content="$title">
  <meta property="og:description" content="$p->{about}">
  <meta property="og:image" content="https://kaioker.github.io/raylith/assets/og-card.png">
  <meta property="og:url" content="$url">
  <meta name="twitter:card" content="summary_large_image">
  <link rel="canonical" href="$url">
  <link rel="icon" type="image/svg+xml" href="../assets/icon.svg">
  <link rel="apple-touch-icon" href="../assets/apple-touch-icon.png">
  <link rel="stylesheet" href="../assets/site.css">
  <link rel="stylesheet" href="../assets/guide.css">
  <script src="../assets/guide.js"></script>
</head>
<body>

<header class="bar">
  <div class="wrap bar-row">
    <a class="name" href="../"><img src="../assets/icon.svg" width="30" height="30" alt="">Raylith Editor</a>
    <nav aria-label="Site">
      <a href="../">What it is</a>
      <a href="index.html" aria-current="true">Guide</a>
      <a href="https://github.com/kaioker/raylith">GitHub</a>
    </nav>
    <a class="btn" href="../#install">Install</a>
  </div>
</header>

<div class="wrap guide">
  <aside>
    <search>
      <input id="find" type="search" placeholder="Search the guide" aria-label="Search the guide" autocomplete="off">
      <ol id="found" hidden></ol>
      <p id="count" role="status"></p>
    </search>
    <details class="contents" open>
      <summary>All pages</summary>
$side    </details>
    <script>if (innerWidth < 941) document.querySelector(".contents").open = false;</script>
    <fieldset class="which">
      <legend>Show shortcuts for</legend>
      <label><input type="radio" name="which" value="mac"> Mac</label>
      <label><input type="radio" name="which" value="pc"> Windows, Linux</label>
    </fieldset>
  </aside>

  <main>
    <article>
      <h1>$p->{title}</h1>
$p->{body}    </article>
    <nav class="turn" aria-label="Before and after this page">
      $turn
    </nav>
  </main>
</div>

<footer>
  <div class="status"><b>CEDAR</b><span>Raylith was designed and directed by kaioker and built by Claude, Anthropic's AI.</span></div>
  <div class="wrap foot">
    <a class="pine" href="https://projectpine.com/"><svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path fill="currentColor" d="M12 1 6.6 8.4h2.2L4.9 13.8h2.5L3 20h7.6v3h2.8v-3H21l-4.4-6.2h2.5l-3.9-5.4h2.2z"/></svg> More by kaioker at projectpine.com</a>
    <nav aria-label="More">
      <a href="../">Raylith Editor</a>
      <a href="https://github.com/kaioker/raylith">Source on GitHub</a>
      <a href="https://github.com/kaioker/raylith/issues">Report a problem</a>
      <a href="https://github.com/kaioker/raylith/edit/main/scripts/site/guide/$name.html">Improve this page</a>
    </nav>
    <p>Raylith runs Claude Code and Codex, but it isn't made, endorsed or supported by Anthropic or OpenAI.</p>
  </div>
</footer>

</body>
</html>
HTML
}

sub check {
    my ($name, $html) = @_;
    my %ids;
    while ($page{$name}{body} =~ /\bid="([\w-]+)"/g) { bad($name, "two sections are called $1") if $ids{$1}++ }
    bad($name, "left over: $1") if $html =~ /(\[\[[^\]]*\]\])/;
    while ($html =~ /(?:href|src)="([^"]+)"/g) {
        my ($file, $at) = split /#/, $1, 2;
        next if $file =~ m{^https?:|^\.\./$};
        if ($file =~ m{^\.\./}) { bad($name, "no $file") unless -e "$docs/guide/$file"; next }
        my $to = $file eq "" ? $name : $file =~ s/\.html$//r;
        if (!$page{$to}) { bad($name, "no page $file"); next }
        bad($name, "no section $to#$at") if defined $at && $page{$to}{body} !~ /\bid="\Q$at\E"/;
    }
}

sub bad { print STDERR "$_[0]: $_[1]\n"; $wrong = 1 }

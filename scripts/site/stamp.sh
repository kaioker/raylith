#!/bin/zsh
# Puts ?v=<hash> on each page's links to "assets/…", or "../assets/…" from the guide: see README.md here.
set -e
cd "${0:A:h}/../../docs"
pages=(index.html guide/*.html)
for f in assets/*; do
  h=$(shasum -a 256 "$f" | cut -c1-8)
  F=$f H=$h perl -pi -e 's{"(\.\./)?\Q$ENV{F}\E(\?v=[0-9a-f]*)?"}{q(") . ($1 // "") . "$ENV{F}?v=$ENV{H}\""}ge' $pages
done
grep -ho '"\(\.\./\)\{0,1\}assets/[^"]*"' $pages | grep -v '?v=' && { echo "links to files that aren't there"; exit 1; }
echo "stamped $(cat $pages | grep -o '?v=' | wc -l | tr -d ' ') links"

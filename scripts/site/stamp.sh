#!/bin/zsh
# Puts ?v=<hash> on each of the page's "assets/…" links: see README.md here.
set -e
cd "${0:A:h}/../../docs"
for f in assets/*; do
  h=$(shasum -a 256 "$f" | cut -c1-8)
  F=$f H=$h perl -pi -e 's{"\Q$ENV{F}\E(\?v=[0-9a-f]*)?"}{"$ENV{F}?v=$ENV{H}"}g' index.html
done
grep -o '"assets/[^"]*"' index.html | grep -v '?v=' && { echo "links to files that aren't there"; exit 1; }
echo "stamped $(grep -o '?v=' index.html | wc -l | tr -d ' ') links"

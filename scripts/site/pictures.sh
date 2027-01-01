#!/bin/zsh
# Takes the website's pictures (native/src/workspace/site.rs) and puts them in docs/assets as WebP.
# On a Mac, after `cargo xtask daemon`, with cwebp (brew install webp):
#   scripts/site/pictures.sh
# A home folder of its own keeps your name, your hosts and your settings out of them.
set -e
root=${0:A:h}/../..
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/home"
print -r -- "PS1='%F{green}ann%f \$ '" > "$tmp/home/.zshrc"
cd "$root/native"
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
HOME="$tmp/home" SHELL=/bin/zsh RAYLITH_SHOTS="$tmp" cargo test site_ -- --ignored
mkdir -p ../docs/assets
for p in "$tmp"/site-*.png; do
  cwebp -quiet -q 88 -alpha_q 100 -m 6 "$p" -o "../docs/assets/${${p:t:r}#site-}.webp"
done
ls -lh ../docs/assets/*.webp

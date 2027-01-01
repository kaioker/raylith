# The website

`docs/index.html` with `docs/assets/`, served by GitHub Pages from `docs/` on `main` at
https://kaioker.github.io/raylith/. Plain HTML, CSS and a little JavaScript.
The home page is changed right there; the guide is made from `guide/` here.

- **The guide** (`docs/guide/`) is written in `scripts/site/guide/`, a file for each page. `guide.pl` puts the bar, the
  list of pages and the footer around each, and fails on a link, a section or a picture that isn't there. Run it, then
  `stamp.sh`. The order of the pages, and how to write keys and pictures, are at the top of `guide.pl`. When the app
  changes, change its page with it: labels are the app's own words.
- **Pictures:** `pictures.sh` takes them from the app itself, on made-up projects and servers
  (`native/src/workspace/site.rs`), and writes them to `docs/assets` as WebP. Run it when the app's look changes.
- **Colors** are the app's (`native/src/theme.rs`, `servers.rs`). The tabs at the top set `--server` for the whole page.
- **The link-preview card** is `og-card.html`, as a 1200×630 picture in `docs/assets/og-card.png`.
- **The icon** is `native/resources/icon.svg` without its margin (`viewBox="108 108 1832 1832"`).
- **After changing anything in `docs/assets`**, run `stamp.sh`. It puts a piece of each file's hash in the page's
  links, so a browser never pairs the new page with a file it kept from the old one.

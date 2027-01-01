# The website

`docs/index.html` with `docs/assets/`, served by GitHub Pages from `docs/` on `main` at
https://kaioker.github.io/raylith/. Plain HTML, CSS and a little JavaScript: nothing to build.

- **Pictures:** `pictures.sh` takes them from the app itself, on made-up projects and servers
  (`native/src/workspace/site.rs`), and writes them to `docs/assets` as WebP. Run it when the app's look changes.
- **Colors** are the app's (`native/src/theme.rs`, `servers.rs`). The tabs at the top set `--server` for the whole page.
- **The link-preview card** is `og-card.html`, as a 1200×630 picture in `docs/assets/og-card.png`.
- **The icon** is `native/resources/icon.svg` without its margin (`viewBox="108 108 1832 1832"`).
- **After changing anything in `docs/assets`**, run `stamp.sh`. It puts a piece of each file's hash in the page's
  links, so a browser never pairs the new page with a file it kept from the old one.

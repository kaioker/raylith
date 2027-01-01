// Raylith's website: the three servers at the top, the Copy buttons, and the newest version.
(() => {
  const tabs = [...document.querySelectorAll("[data-to]")];
  const pick = (tab) => {
    document.documentElement.dataset.server = tab.dataset.to;
    for (const t of tabs) {
      t.setAttribute("aria-selected", t === tab);
      t.tabIndex = t === tab ? 0 : -1;
    }
    document.getElementById("shot").setAttribute("aria-labelledby", tab.id);
    document.querySelector("[data-name]").textContent = tab.dataset.to.toUpperCase();
  };
  tabs.forEach((tab, i) => {
    tab.addEventListener("click", () => pick(tab));
    tab.addEventListener("keydown", (e) => {
      const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!by) return;
      const next = tabs[(i + by + tabs.length) % tabs.length];
      pick(next);
      next.focus();
    });
  });

  for (const b of document.querySelectorAll("[data-copy]")) {
    const code = b.previousElementSibling;
    b.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(code.textContent);
        b.textContent = "Copied";
      } catch {
        getSelection().selectAllChildren(code); // not allowed to copy: it's selected, ready for ⌘C
        b.textContent = "Selected";
      }
      setTimeout(() => (b.textContent = "Copy"), 2000);
    });
  }

  fetch("https://api.github.com/repos/kaioker/raylith/releases/latest")
    .then((r) => (r.ok ? r.json() : null))
    .then((release) => {
      if (!release) return;
      document.querySelector("[data-version]").textContent = `, version ${release.tag_name.replace(/^v/, "")}`;
      const dmg = release.assets.find((a) => a.name.endsWith(".dmg"));
      if (dmg) document.querySelector("[data-dmg]").href = dmg.browser_download_url;
    })
    .catch(() => {}); // the page says enough without it
})();

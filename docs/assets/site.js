// Raylith's website: the three servers at the top, the install command for the computer
// it's read on and its shortcuts, the Copy buttons, and the newest version.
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

  if (/Windows/.test(navigator.userAgent)) {
    for (const c of document.querySelectorAll("[data-command]")) {
      c.textContent = "irm https://raw.githubusercontent.com/kaioker/raylith/main/install.ps1 | iex";
      c.classList.add("ps");
    }
    document.querySelector("[data-where]").textContent = "For Windows, in PowerShell.";
    document.querySelector("[data-shell]").textContent = "PowerShell";
  }

  if (!/Mac|iPhone|iPad/.test(navigator.userAgent)) {
    for (const keys of document.querySelectorAll("[data-other]")) {
      keys.replaceChildren(...keys.dataset.other.split(" ").map((k) => {
        const key = document.createElement("kbd");
        key.textContent = k;
        return key;
      }));
    }
  }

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
      for (const link of document.querySelectorAll("[data-file]")) {
        const file = release.assets.find((a) => a.name.endsWith(link.dataset.file));
        if (file) link.href = file.browser_download_url;
      }
    })
    .catch(() => {}); // the page says enough without it
})();

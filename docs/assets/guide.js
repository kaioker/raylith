// The guide: whose shortcuts to show, the search, and the Copy buttons.
(() => {
  const root = document.documentElement;
  const saved = () => { try { return localStorage.getItem("keys"); } catch { return null; } };
  const mine = /Mac|iPhone|iPad/.test(navigator.userAgent) ? "mac" : "pc";
  root.dataset.keys = saved() === "mac" || saved() === "pc" ? saved() : mine; // before the page is drawn

  // Every section of every page: its heading, its words, and where it is.
  const sections = (doc, url) => {
    const title = doc.querySelector("article h1").textContent;
    const all = [{ title, head: title, also: "", url, text: "" }];
    for (const el of doc.querySelector("article").children) {
      if (/^H[23]$/.test(el.tagName)) {
        const id = el.id || all.at(-1).id;
        all.push({ title, head: el.textContent, also: el.dataset.also ?? "", id, url: id ? `${url}#${id}` : url, text: "" });
      } else if (el.tagName !== "H1") {
        const copy = el.cloneNode(true);
        copy.querySelectorAll(root.dataset.keys === "mac" ? ".pc" : ".mac").forEach((k) => k.remove());
        copy.querySelectorAll("kbd, td, th, li, b").forEach((k) => k.append(" "));
        all.at(-1).text += " " + copy.textContent;
      }
    }
    for (const s of all) s.text = s.text.replace(/\s+/g, " ").trim();
    return all;
  };
  const read = async (link) => {
    const url = link.getAttribute("href");
    const page = await fetch(url);
    if (!page.ok) throw new Error(url);
    return sections(new DOMParser().parseFromString(await page.text(), "text/html"), url);
  };

  // A section counts when it has every word; in its heading counts for more.
  const rank = (all, words) => all
    .map((s) => {
      const head = `${s.head} ${s.also} ${s.title}`.toLowerCase(), text = s.text.toLowerCase();
      if (!words.every((w) => head.includes(w) || text.includes(w))) return null;
      const named = `${s.head} ${s.also}`.toLowerCase();
      const inHead = words.filter((w) => named.includes(w)).length;
      const whole = text.includes(words.join(" ")) ? 2 : 0;
      return { s, score: inHead * 5 + whole - (s.url.startsWith("index") ? 20 : 0) }; // the contents page says it all shorter
    })
    .filter(Boolean)
    .sort((a, b) => b.score - a.score);

  const line = (s, words) => { // the words around the first match, with the matches marked
    const low = s.text.toLowerCase();
    const at = Math.max(0, Math.min(...words.map((w) => low.indexOf(w)).filter((i) => i >= 0), low.length) - 40);
    const from = at ? s.text.indexOf(" ", at) + 1 : 0;
    const out = document.createElement("span");
    let rest = s.text.slice(from, from + 110);
    while (rest) {
      const hits = words.map((w) => [rest.toLowerCase().indexOf(w), w.length]).filter(([i]) => i >= 0);
      if (!hits.length) break;
      const [i, n] = hits.sort((a, b) => a[0] - b[0])[0];
      const mark = document.createElement("mark");
      mark.textContent = rest.slice(i, i + n);
      out.append(rest.slice(0, i), mark);
      rest = rest.slice(i + n);
    }
    out.append(rest + "…");
    return out;
  };

  addEventListener("DOMContentLoaded", () => {
    for (const r of document.querySelectorAll("[name=which]")) {
      r.checked = r.value === root.dataset.keys;
      r.addEventListener("change", () => {
        root.dataset.keys = r.value;
        try { localStorage.setItem("keys", r.value); } catch {} // it holds for this page
      });
    }

    for (const b of document.querySelectorAll("[data-copy]")) {
      const code = b.previousElementSibling;
      b.addEventListener("click", async () => {
        try {
          await navigator.clipboard.writeText(code.textContent);
          b.textContent = "Copied";
        } catch {
          getSelection().selectAllChildren(code);
          b.textContent = "Selected";
        }
        setTimeout(() => (b.textContent = "Copy"), 2000);
      });
    }

    const box = document.getElementById("find"), found = document.getElementById("found"), count = document.getElementById("count");
    let all; // read once, when the search is first used
    const load = () => (all ??= Promise.all([...document.querySelectorAll(".contents ul > li > a")].map(read)).then((p) => p.flat()));
    const show = async () => {
      const asked = box.value;
      const words = asked.toLowerCase().split(/\s+/).filter(Boolean);
      let hits = [];
      if (words.join("").length > 1) {
        try {
          hits = rank(await load(), words);
        } catch {
          all = undefined;
          count.textContent = "The search couldn't read the guide. Try again in a moment.";
          return;
        }
        if (box.value !== asked) return; // typed on meanwhile
        count.textContent = hits.length ? "" : `Nothing about “${asked.trim()}”.`;
      } else count.textContent = "";
      found.replaceChildren(...hits.slice(0, 8).map(({ s }) => {
        const li = document.createElement("li"), a = document.createElement("a"), b = document.createElement("b");
        b.textContent = s.head === s.title ? s.title : `${s.title}: ${s.head}`;
        a.href = s.url;
        a.append(b, line(s, words));
        li.append(a);
        return li;
      }));
      found.hidden = !hits.length;
    };
    const clear = () => { box.value = ""; show(); };
    box.addEventListener("focus", () => load().catch(() => (all = undefined)));
    box.addEventListener("input", show);
    box.addEventListener("keydown", (e) => {
      if (e.key === "Enter") found.querySelector("a")?.click();
      if (e.key === "Escape") clear();
    });
    found.addEventListener("click", clear); // also when it's a section of this page
    addEventListener("keydown", (e) => {
      if (e.key !== "/" || e.metaKey || e.ctrlKey || e.altKey || /INPUT|TEXTAREA/.test(document.activeElement.tagName)) return;
      e.preventDefault();
      box.focus();
    });
  });
})();

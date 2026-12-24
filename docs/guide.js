// Lua highlighting: a small tokenizer, so the page needs no library.
// Blocks with vd.* calls or Lua keywords are Lua; others get # comments only.
const LUA_KW = new Set("and break do else elseif end false for function goto if in local nil not or repeat return then true until while".split(" "));
const LUA_LIB = new Set("vd string table math os io ipairs pairs tostring tonumber assert require print type error pcall select setmetatable".split(" "));
const LUA_TOKEN = /(--\[\[[\s\S]*?\]\]|--[^\n]*)|("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|\[\[[\s\S]*?\]\])|(\b0x[\da-fA-F]+|\b\d+(?:\.\d+)?(?:[eE][-+]?\d+)?)|([A-Za-z_]\w*(?=\s*[({"]))|([A-Za-z_]\w*)/g;
const esc = t => t.replace(/&/g, "&amp;").replace(/</g, "&lt;");
const span = (cls, t) => `<span class="tk-${cls}">${esc(t)}</span>`;
const isLua = t => /(^|\n)\s*(local |--|vd\.)|\bend\b/.test(t) && !/^import /.test(t);
for (const code of document.querySelectorAll("pre:not(.screen) > code")) {
  const text = code.textContent;
  if (isLua(text)) {
    let out = "", last = 0;
    for (const m of text.matchAll(LUA_TOKEN)) {
      out += esc(text.slice(last, m.index));
      const [tok, com, str, num, call, word] = m;
      out += com ? span("c", tok) : str ? span("s", tok) : num ? span("n", tok)
        : LUA_KW.has(tok) ? span("k", tok) : LUA_LIB.has(tok) ? span("l", tok)
        : call ? span("f", tok) : esc(tok);
      last = m.index + tok.length;
    }
    code.innerHTML = out + esc(text.slice(last));
  } else {
    code.innerHTML = text.split("\n").map(l => {
      const i = l.search(/(^|\s)#\s/);
      return i < 0 ? esc(l) : esc(l.slice(0, i)) + span("c", l.slice(i));
    }).join("\n");
  }
}

// A copy button on each code block.
for (const pre of document.querySelectorAll("pre:not(.screen)")) {
  const wrap = document.createElement("div");
  wrap.className = "code";
  pre.replaceWith(wrap);
  wrap.append(pre);
  const b = document.createElement("button");
  b.type = "button"; b.className = "copy"; b.textContent = "copy";
  b.setAttribute("aria-label", "Copy code");
  b.addEventListener("click", async () => {
    try { await navigator.clipboard.writeText(pre.textContent); b.textContent = "copied"; }
    catch { b.textContent = "failed"; }
    setTimeout(() => { b.textContent = "copy"; }, 1500);
  });
  wrap.append(b);
}

// A link on each heading, for sharing a section.
for (const h of document.querySelectorAll("main h2[id], main h3[id]")) {
  const a = document.createElement("a");
  a.className = "anchor"; a.href = "#" + h.id; a.textContent = "#";
  a.setAttribute("aria-label", "Link to this section");
  h.append(a);
}

// Contents: open on desktop, collapsed on phones.
const narrow = matchMedia("(max-width: 52rem)");
const toc = document.getElementById("toc");
const syncToc = () => { toc.open = !narrow.matches; };
syncToc();
narrow.addEventListener("change", syncToc);
toc.addEventListener("click", e => { if (e.target.tagName === "A" && narrow.matches) toc.open = false; });

// Mark the section being read in the contents.
const links = new Map([...toc.querySelectorAll('a[href^="#"]')].map(a => [a.hash.slice(1), a]));
const heads = [...links.keys()].map(id => document.getElementById(id));
const markSection = () => {
  const de = document.documentElement;
  // The last sections can't scroll up to the line; at the bottom trust the link clicked.
  const atEnd = scrollY + innerHeight >= de.scrollHeight - 2;
  const clicked = heads.find(h => h.id === location.hash.slice(1));
  const current = !atEnd ? heads.findLast(h => h.getBoundingClientRect().top <= 80)
    : clicked?.getBoundingClientRect().top >= 0 ? clicked : heads.at(-1);
  for (const a of links.values()) a.removeAttribute("aria-current");
  if (current) links.get(current.id).setAttribute("aria-current", "true");
};
addEventListener("scroll", markSection, { passive: true });
addEventListener("hashchange", markSection);
markSection();

// Recordings: one frame at a time, with step buttons and ← →.
for (const rec of document.querySelectorAll(".rec")) {
  const frames = [...rec.querySelectorAll("li")];
  if (frames.length < 2) continue;
  rec.classList.add("player");
  rec.tabIndex = 0;
  rec.setAttribute("aria-label", "Recording: use the step buttons or the arrow keys");
  const bar = document.createElement("div");
  bar.className = "ctl";
  const button = (text, label) => {
    const b = document.createElement("button");
    b.type = "button"; b.textContent = text; b.setAttribute("aria-label", label);
    bar.append(b);
    return b;
  };
  const prev = button("←", "Previous step");
  const steps = frames.map((_, i) => button(String(i + 1), `Step ${i + 1}`));
  const next = button("→", "Next step");
  let at = 0;
  const show = i => {
    at = Math.max(0, Math.min(frames.length - 1, i));
    frames.forEach((f, j) => { f.hidden = j !== at; });
    steps.forEach((b, j) => b.toggleAttribute("aria-current", j === at));
    prev.disabled = at === 0;
    next.disabled = at === frames.length - 1;
    rec.dispatchEvent(new CustomEvent("step", { detail: at })); // for demo.js
  };
  prev.addEventListener("click", () => show(at - 1));
  next.addEventListener("click", () => show(at + 1));
  steps.forEach((b, j) => b.addEventListener("click", () => show(j)));
  rec.addEventListener("keydown", e => {
    const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (d) { e.preventDefault(); show(at + d); }
  });
  rec.prepend(bar);
  show(0);
}

// Filter a table as you type (matches the row text and its data-keys or data-ex).
for (const box of document.querySelectorAll("input.tablefilter")) {
  const table = document.getElementById(box.dataset.table);
  const rows = [...table.querySelectorAll("tr:has(td)")];
  const groupRows = [...table.querySelectorAll("tr.kgroup")];
  box.addEventListener("input", () => {
    const q = box.value.trim().toLowerCase();
    for (const r of rows) {
      const text = (r.textContent + " " + (r.dataset.keys ?? "") + " " + (r.dataset.ex ?? "")).toLowerCase();
      r.hidden = q !== "" && !text.includes(q);
    }
    // a group heading shows while any of its rows does
    for (const h of groupRows) {
      let r = h.nextElementSibling, any = false;
      while (r && !r.classList.contains("kgroup")) { any ||= !r.hidden; r = r.nextElementSibling; }
      h.hidden = !any;
    }
  });
}

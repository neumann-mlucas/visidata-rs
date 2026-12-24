// "Try it" on each recording (S-104): vdrs itself, as WebAssembly, in place of
// the recorded screen. The step buttons then run the recorded steps in it, and
// the reader types any other key. guide.js owns the step buttons.
const DEMO_ROWS = 20;

// The worker all recordings share, started on the first click.
const demo = {
  worker: null,
  waiting: new Map(), // request id -> {resolve, reject}
  id: 0,
  ask(request) {
    if (!this.worker) {
      this.worker = new Worker("demo-worker.js");
      this.worker.onmessage = ({ data }) => {
        const { resolve, reject } = this.waiting.get(data.id);
        this.waiting.delete(data.id);
        if (data.crashed) this.stop(data.error);
        if (data.error === undefined) resolve(data.html); else reject(new Error(data.error));
      };
      this.worker.onerror = e => this.stop(e.message || "the worker stopped");
    }
    return new Promise((resolve, reject) => {
      this.waiting.set(++this.id, { resolve, reject });
      this.worker.postMessage({ id: this.id, ...request });
    });
  },
  // The next `ask` starts a new worker.
  stop(why) {
    this.worker?.terminate();
    this.worker = null;
    for (const { reject } of this.waiting.values()) reject(new Error(why));
    this.waiting.clear();
  },
};

const NAMED = {
  Enter: "CR", Escape: "Esc", Tab: "Tab", Backspace: "BS", Delete: "Del", Insert: "Insert",
  ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down",
  Home: "Home", End: "End", PageUp: "PgUp", PageDown: "PgDn", " ": "Space",
};

// The key as vdrs writes it (`g`, `<C-d>`, `<S-Left>`), or null for a key that
// stays with the browser: Meta, a bare modifier, a dead key.
const keyToken = e => {
  if (e.metaKey || e.isComposing) return null;
  const named = NAMED[e.key] ?? (/^F\d+$/.test(e.key) ? e.key : null);
  if (!named && [...e.key].length !== 1) return null;
  // AltGr writes a character; Windows reports it as Ctrl and Alt too
  const altGr = e.getModifierState("AltGraph");
  const mods = (e.ctrlKey && !altGr ? "C-" : "") + (named && e.shiftKey && e.key !== " " ? "S-" : "")
    + (e.altKey && !altGr ? "A-" : "");
  return named || mods ? `<${mods}${named ?? e.key}>` : e.key;
};

let stopLive = null; // ends the live recording; one runs at a time

const addTry = rec => {
  const frames = [...rec.querySelectorAll("li")];
  const steps = frames.map(f => f.dataset.script);
  const files = rec.dataset.files.split("\n");
  const button = document.createElement("button");
  button.type = "button"; button.className = "try"; button.textContent = "Try it";
  const firstStep = rec.querySelector(".ctl button:nth-child(2)"); // after ←
  rec.querySelector(".ctl").append(button);

  let at = 0;
  let live = null; // {term, hint} while vdrs runs here

  // Show the reply to `request`; a later request may have replaced this one.
  const send = async request => {
    const { term, hint } = live;
    const latest = live.latest = {};
    // a fast reply must not flicker
    const busy = setTimeout(() => term.classList.add("busy"), 150);
    try {
      const html = await demo.ask(request);
      if (live?.term !== term) return;
      if (html === "") { // q on the last sheet
        firstStep.click();
        hint.prepend("vdrs quit; it opened the file again. ");
        return;
      }
      const { scrollLeft } = term.firstElementChild ?? { scrollLeft: 0 };
      term.innerHTML = html;
      term.firstElementChild.scrollLeft = scrollLeft;
    } catch (e) {
      if (live?.term === term) hint.textContent = `The demo stopped: ${e.message}. Pick a step to start it again.`;
    } finally {
      clearTimeout(busy);
      if (live?.latest === latest) term.classList.remove("busy");
    }
  };

  // Every jump replays from the open file, so the screen is the recorded
  // one whatever the reader typed before.
  const openAt = i => {
    const next = frames[i + 1]?.querySelector(".keys");
    live.hint.textContent = "Click the screen and type any key; Shift-Tab leaves it. ";
    if (next?.textContent.trim()) live.hint.append("Next step: ", ...next.cloneNode(true).childNodes);
    return send({ open: files, rows: DEMO_ROWS, steps: steps.slice(0, i + 1) });
  };

  const stop = () => {
    live.term.remove(); live.hint.remove();
    live = stopLive = null;
    rec.classList.remove("live");
    button.textContent = "Try it";
  };

  const start = async () => {
    stopLive?.();
    stopLive = stop;
    const term = document.createElement("div");
    term.className = "term"; term.tabIndex = 0;
    term.setAttribute("role", "application");
    term.setAttribute("aria-label", "Live vdrs. Shift-Tab leaves it.");
    term.innerHTML = '<pre class="screen"><span class="l">Loading vdrs (about 11 MB, once)…</span></pre>';
    term.addEventListener("keydown", e => {
      e.stopPropagation(); // the arrow keys are vdrs's here, not the player's
      if (e.key === "Tab" && e.shiftKey) return;
      const keys = keyToken(e);
      if (keys === null) return;
      e.preventDefault();
      send({ keys });
    });
    const hint = document.createElement("p");
    hint.className = "hint keys";
    live = { term, hint };
    rec.classList.add("live");
    rec.append(term, hint);
    button.textContent = "Stop";
    term.focus({ preventScroll: true });
    await openAt(at);
  };

  button.addEventListener("click", () => (live ? stop() : start()));
  rec.addEventListener("step", e => {
    at = e.detail;
    if (live) openAt(at);
  });
};

// The published site has the build; a local copy of docs/ may not.
fetch("demo/vdrs.wasm", { method: "HEAD" }).then(res => {
  if (res.ok) document.querySelectorAll(".rec.player[data-files]").forEach(addTry);
}, () => {});

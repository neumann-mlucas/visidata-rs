// Runs vdrs (demo/vdrs.wasm) off the page's thread (S-104). Each message
// {id, ...request} gets one reply: {id, html} or {id, error}, and `crashed`
// when this worker can't go on. Requests:
//   {open: [file, ...], rows, steps}  open the first fixture, the others next
//                                     to it, then run the steps
//   {keys: "g g <C-d>"}               press keys
// A step is the lines of a golden script: keys, `> text` (type it and Enter)
// or `>> text` (type it). `html` is "" after vdrs quit.
/* global createVdrs */
let vdrs; // the promise of the loaded module

const load = () => {
  importScripts("demo/vdrs.js");
  return createVdrs({ locateFile: f => "demo/" + f });
};

// An error that vdrs or a fetch reported: the module still works.
class Refused extends Error {}

const call = (m, name, args) => {
  const html = m.ccall(name, "string", args.map(a => typeof a), args);
  if (html.startsWith("!")) throw new Refused(html.slice(1));
  return html;
};

const runLine = (m, line) => {
  const text = line.match(/^>>? (.*)$/)?.[1];
  if (text === undefined) return call(m, "demo_keys", [line]);
  const html = call(m, "demo_type", [text]);
  return line.startsWith(">> ") ? html : call(m, "demo_keys", ["<CR>"]);
};

// It writes the fixtures again each time: the reader may have saved over one.
const open = async (m, { open: files, rows, steps }) => {
  await Promise.all(files.map(async f => {
    const res = await fetch("fixtures/" + f);
    if (!res.ok) throw new Refused(`fixtures/${f}: HTTP ${res.status}`);
    m.FS.writeFile(f, new Uint8Array(await res.arrayBuffer()));
  }));
  let html = call(m, "demo_open", [files[0], rows]);
  for (const step of steps) {
    for (const line of step.split("\n")) if (line) html = runLine(m, line);
  }
  return html;
};

// One request at a time: `open` waits for its files.
let last = Promise.resolve();
onmessage = ({ data: { id, ...req } }) => {
  last = last.then(async () => {
    try {
      const m = await (vdrs ??= load());
      postMessage({ id, html: req.open ? await open(m, req) : call(m, "demo_keys", [req.keys]) });
    } catch (e) {
      // any other error is a failed load or a trap
      postMessage({ id, error: String(e?.message ?? e), crashed: !(e instanceof Refused) });
    }
  });
};

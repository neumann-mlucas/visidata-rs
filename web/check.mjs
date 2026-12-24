// Replay every recording of docs/workflows.html in the WebAssembly build and
// compare each screen with the page (S-104). It runs docs/demo-worker.js
// itself, with the browser functions the worker needs.
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import vm from "node:vm";

const root = join(import.meta.dirname, "..");
const docs = join(root, "docs");
const build = join(root, "target/web/demo");
const require = createRequire(import.meta.url);
const ROWS = 10; // the recordings' height

let reply;
globalThis.postMessage = m => reply(m);
globalThis.fetch = async path => new Response(readFileSync(join(docs, path)));
globalThis.importScripts = () => {
  const create = require(join(build, "vdrs.js"));
  globalThis.createVdrs = () => create({ locateFile: f => join(build, f) });
};
vm.runInThisContext(readFileSync(join(docs, "demo-worker.js"), "utf8"));
const ask = data => new Promise(resolve => { reply = resolve; globalThis.onmessage({ data }); });

const attr = s => s.replaceAll("&#10;", "\n").replaceAll("&quot;", '"')
  .replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");
const lines = html => html.replaceAll('<span class="l">', "\n")
  .replace(/<[^>]*>/g, "").replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");

const page = readFileSync(join(docs, "workflows.html"), "utf8");
let failed = 0, checked = 0;
for (const [, files, body] of page.matchAll(/<figure class="rec" data-files="([^"]*)">([\s\S]*?)<\/figure>/g)) {
  const frames = [...body.matchAll(/<li data-script="([^"]*)">[\s\S]*?(<pre[\s\S]*?<\/pre>)<\/li>/g)];
  const steps = frames.map(f => attr(f[1]));
  for (const [i, [, , want]] of frames.entries()) {
    checked++;
    const got = await ask({ id: checked, open: attr(files).split("\n"), rows: ROWS, steps: steps.slice(0, i + 1) });
    if (got.html === want) continue;
    failed++;
    console.log(`${attr(files)} step ${i + 1}: ${got.error ?? "another screen"}`);
    if (got.crashed) process.exit(1);
    if (got.html) console.log(`--- page${lines(want)}\n--- demo${lines(got.html)}`);
  }
}
console.log(`web-check: ${checked - failed} of ${checked} screens match`);
process.exit(failed || !checked ? 1 : 0);

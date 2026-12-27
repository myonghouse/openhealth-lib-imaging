// Package the built, relative ESM graph and local WASM into one offline file.
import { readFileSync, writeFileSync } from "node:fs";
const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const modules = new Map();
function inlineImports(path) {
  const url = new URL(path, root);
  return read(url).replace(
    /\bfrom\s+["'](\.{1,2}\/[^"']+\.js)["']/g,
    (_, specifier) => {
      const dependency = new URL(specifier, url);
      if (!modules.has(dependency.href)) {
        const js = inlineImports(dependency);
        modules.set(
          dependency.href,
          "data:text/javascript;base64," + Buffer.from(js).toString("base64"),
        );
      }
      return "from " + JSON.stringify(modules.get(dependency.href));
    },
  );
}

const wasm = readFileSync(new URL("dist/wasm/imaging_bg.wasm", root)).toString(
  "base64",
);
// A blob worker has an opaque origin when the page opens from file://.
// Embed the wasm-bindgen module directly so startup requires no import fetch.
const glue = read("dist/wasm/imaging.js");
const init = glue.match(/export \{ initSync, (\w+) as default \}/)?.[1];
if (!init) throw Error("Unexpected wasm-bindgen module");
const worker = read("examples/viewer/worker.js")
  .replace(/^import init, \{ Imaging \} from .*;$/m, () =>
    glue
      .replace("export class Imaging", "class Imaging")
      .replace(/export \{ initSync, \w+ as default \};/, "")
      .replace("import.meta.url", "self.location.href"),
  )
  .replace(
    "const ready = init();",
    () =>
      `const ready = ${init}({module_or_path: Uint8Array.from(atob("${wasm}"), c => c.charCodeAt(0))});`,
  );
const app = inlineImports("examples/viewer/viewer.js")
  .replace('{ type: "module" }', '{ type: "classic" }')
  .replace(
    '"/examples/viewer/worker.js"',
    () =>
      `URL.createObjectURL(new Blob([${JSON.stringify(worker)}],{type:"text/javascript"}))`,
  );
const html = read("examples/viewer/index.html")
  .replace(
    '<meta charset="utf-8" />',
    `<meta charset="utf-8" />
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval' data: blob:; worker-src blob:; style-src 'unsafe-inline'; img-src data:; connect-src 'none'">`,
  )
  .replace(
    /<link rel="stylesheet"[^>]*>/,
    () => `<style>${read("examples/viewer/viewer.css")}</style>`,
  )
  .replace(
    /<script type="module"[^>]*><\/script>/,
    () => `<script type="module">${app}</script>`,
  );
if (
  !html.includes(wasm) ||
  !html.includes("worker-src blob:") ||
  html.includes('src="/examples/')
)
  throw Error("Unexpected viewer entry point");
writeFileSync(new URL("dist/ImagingViewer.html", root), html);
console.log("Built dist/ImagingViewer.html");

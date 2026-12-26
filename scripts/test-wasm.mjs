import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, { Imaging } from "../dist/wasm/imaging.js";

const file = (path) => readFile(new URL(path, import.meta.url));
await init({ module_or_path: await file("../dist/wasm/imaging_bg.wasm") });
const session = new Imaging();
const run = (cmd, input = new Uint8Array()) =>
  session.execute(JSON.stringify(cmd), input);
try {
  const { series } = JSON.parse(new TextDecoder().decode(run({ op: "demo" })));
  const [w, h] = series[0].dims;
  assert.equal(
    run({ op: "render", plane: "axial", width: 1000, index: 0 }).length,
    w * h * 4,
  );
  const packed = run(
    { op: "anatomy" },
    await file("../public/atlas/z-anatomy-musculoskeletal.glb"),
  );
  const n = new DataView(packed.buffer, packed.byteOffset).getUint32(0, true);
  const { parts } = JSON.parse(
    new TextDecoder().decode(packed.subarray(4, 4 + n)),
  );
  assert.equal(new Set(parts.map((p) => p.node)).size, 960);
  console.log("WASM CT rendering and anatomy mesh loading passed");
} finally {
  session.free();
}

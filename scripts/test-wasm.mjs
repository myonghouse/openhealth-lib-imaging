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
  const swap = { op: "set_segment_plane", series: 0, plane: "axial", index: 80 };
  const pixels = new Uint8Array(w * h);
  pixels[88 * w + 112] = 1;
  const previous = run(swap, pixels);
  assert.deepEqual(previous, new Uint8Array(w * h));
  const projection = { op: "render", plane: "mip", size: 512, segmented: true };
  const foreground = (rgba) => rgba.some((value, i) => i % 4 === 0 && value > 0);
  assert.ok(foreground(run(projection)));
  assert.deepEqual(run(swap, previous), pixels);
  assert.ok(!foreground(run(projection)));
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

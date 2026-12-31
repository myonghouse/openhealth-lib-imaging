// Synthetic Part 10 instance. No filesystem access to patient files.
import { readFile, mkdtemp, writeFile, rm } from "node:fs/promises";
import { gzipSync } from "node:zlib";
import assert from "node:assert/strict";
import init, { Imaging } from "../dist/wasm/imaging.js";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";

const u16 = n => Buffer.from([n & 255, n >> 8]);
const u32 = n => Buffer.concat([u16(n), u16(n >> 16)]);
function tag(g, e, vr, value) {
  let data = Buffer.from(value);
  if (data.length % 2) data = Buffer.concat([data, Buffer.from([vr === "UI" ? 0 : 32])]);
  const size = ["OB", "OW"].includes(vr) ? Buffer.concat([u16(0), u32(data.length)]) : u16(data.length);
  return Buffer.concat([u16(g), u16(e), Buffer.from(vr), size, data]);
}
const sop = "1.2.840.10008.5.1.4.1.1.2";
const meta = Buffer.concat([
  tag(2, 1, "OB", [0, 1]), tag(2, 2, "UI", sop), tag(2, 3, "UI", "1.2.3.4"),
  tag(2, 16, "UI", "1.2.840.10008.1.2.1"), tag(2, 18, "UI", "1.2.3"),
]);
const dicom = Buffer.concat([
  Buffer.alloc(128), Buffer.from("DICM"), tag(2, 0, "UL", u32(meta.length)), meta,
  tag(8, 22, "UI", sop), tag(8, 24, "UI", "1.2.3.4"), tag(8, 96, "CS", "CT"),
  tag(32, 13, "UI", "1.2"), tag(32, 14, "UI", "1.2.3"),
  tag(40, 2, "US", u16(1)), tag(40, 4, "CS", "MONOCHROME2"),
  ...[[16, 2], [17, 2], [256, 16], [257, 16], [258, 15], [259, 0]].map(
    ([e, n]) => tag(40, e, "US", u16(n))),
  tag(0x7fe0, 16, "OW", [0, 0, 1, 0, 2, 0, 3, 0]),
]);
await init({ module_or_path: await readFile(new URL("../dist/wasm/imaging_bg.wasm", import.meta.url)) });
const engine = new Imaging();
const run = (op, bytes = new Uint8Array()) => engine.execute(JSON.stringify({ op }), bytes);
try {
  const info = JSON.parse(new TextDecoder().decode(run("folder_info",dicom)));
  assert.deepEqual(info.dims,[2,2,1]);
  const inputs = [gzipSync(dicom)];
  if (process.argv.includes("--bsdtar")) {
    const directory = await mkdtemp(tmpdir() + "/imaging-");
    try {
      await writeFile(directory + "/image", dicom);
      for (const format of ["7zip", "ustar"]) {
        const result = spawnSync("bsdtar", ["--format", format, "-cf", "-", "-C", directory, "image"]);
        assert.equal(result.status, 0);
        inputs.push(result.stdout);
      }
    } finally {
      await rm(directory, { recursive: true });
    }
  }
  for (const input of inputs) {
    run("export_begin");
    run("export_add", input);
    const zip = run("export_finish");
    run("add", zip);
    const catalog = JSON.parse(new TextDecoder().decode(run("catalog")));
    assert.deepEqual(catalog.series[0].dims, [2, 2, 1]);
    assert.equal(new TextDecoder().decode(run("export_pixels")), "0 1\n2 3\n");
    assert.deepEqual(run("export_raw"),new Uint8Array(new Float32Array([0,1,2,3]).buffer));
    run("clear");
  }
  console.log("WASM archive import, export and pixel round trip passed");
} finally {
  engine.free();
}

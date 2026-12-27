import test from "node:test";
import assert from "node:assert/strict";
import { setImmediate as tick } from "node:timers/promises";
import {
  MaskEditor,
  paintMask,
  renderCommand,
  FrameRenderer,
  frameReady,
  sliceVoxel,
  viewGeometry,
} from "@openhealth/imaging/dicom";

test("view changes preserve source coordinates and reject unsupported 3D", () => {
  const series = { dims: [5, 6, 7], stack: true, video: false };
  const focus = [2, 4, 1];
  for (const [plane, index, width, height, point] of [
    ["axial", 1, 5, 6, [2, 4]],
    ["coronal", 4, 5, 7, [2, 5]],
    ["sagittal", 2, 6, 7, [4, 5]],
  ]) {
    assert.deepEqual(viewGeometry(series, plane, focus), {
      plane,
      index,
      width,
      height,
      point,
    });
    assert.deepEqual(
      sliceVoxel(
        series,
        plane,
        index,
        point.map((x) => x + 0.9),
      ),
      focus,
    );
  }
  for (const plane of ["mip", "volume", "mesh"]) {
    assert.deepEqual(viewGeometry(series, plane, focus, 184), {
      plane,
      index: 0,
      width: 184,
      height: 184,
      point: null,
    });
    assert.throws(
      () => viewGeometry({ ...series, stack: false }, plane, focus),
      /geometry/,
    );
  }
  assert.throws(() => sliceVoxel(series, "axial", 0, [5, 1]), /point/);
  assert.throws(
    () => viewGeometry({ ...series, video: true }, "axial", focus),
    /geometry/,
  );
  assert.throws(() => viewGeometry(series, "mesh", focus, 12), /size/);
});

test("plane undo and redo obey the byte limit and survive a rejected edit", async () => {
  let fail = false;
  const planes = new Map();
  const editor = new MaskEditor(
    async ({ op, series, plane, index }, bytes) => {
      assert.equal(series, 7);
      const key = plane + index;
      const previous = planes.get(key) ?? new Uint8Array(2);
      if (op === "set_segment_plane") {
        if (fail) throw Error("mask");
        planes.set(key, bytes);
      } else assert.equal(op, "segment_plane");
      return previous.slice();
    },
    7,
    4,
  );
  const replacement = Uint8Array.of(0, 1);
  const first = editor.replace("axial", 0, replacement);
  replacement.fill(0);
  await assert.rejects(editor.undo(), /busy/);
  await first;
  assert.deepEqual(await editor.read("axial", 0), Uint8Array.of(0, 1));
  await editor.replace("coronal", 1, Uint8Array.of(1, 1));
  await editor.replace("sagittal", 0, Uint8Array.of(1, 0));
  fail = true;
  await assert.rejects(editor.undo(), /mask/);
  assert.equal(editor.revision, 3);
  assert.ok(editor.canUndo);
  fail = false;
  assert.ok(await editor.undo());
  assert.ok(await editor.undo());
  assert.equal(await editor.undo(), false);
  assert.deepEqual(await editor.read("coronal", 1), Uint8Array.of(0, 0));
  assert.ok(await editor.redo());
  assert.deepEqual(await editor.read("coronal", 1), Uint8Array.of(1, 1));
  assert.equal(await editor.replace("axial", 0, Uint8Array.of(0, 1)), false);
  assert.ok(editor.canRedo);
  await editor.replace("axial", 0, Uint8Array.of(1, 0));
  assert.equal(editor.canRedo, false);
  assert.equal(editor.revision, 7);
});

test("obsolete slabs never paint and returning to an in-flight view reuses it", async (t) => {
  const saved = globalThis.ImageData;
  globalThis.ImageData = class {
    constructor(data) {
      this.data = data;
    }
  };
  t.after(() => {
    if (saved) globalThis.ImageData = saved;
    else delete globalThis.ImageData;
  });
  const queue = [],
    painted = [];
  const source = {
    request: () => new Promise((resolve) => queue.push(resolve)),
  };
  const canvas = {
    width: 1,
    height: 1,
    dataset: {},
    style: {},
    getContext: () => ({
      putImageData: (image) => painted.push(image.data[0]),
    }),
  };
  const renderer = new FrameRenderer(canvas, assert.fail);
  const draw = (start, plane = "volume") => {
    const key = JSON.stringify({
      op: "render",
      series: 0,
      plane,
      start,
      end: 20,
    });
    renderer.render(source, key, 1, 1);
    return key;
  };
  draw(0);
  draw(1);
  queue.shift()(Uint8Array.of(1, 0, 0, 255));
  await tick();
  assert.deepEqual(painted, []);
  draw(1, "mesh");
  const last = draw(1);
  queue.shift()(Uint8Array.of(2, 0, 0, 255));
  await tick();
  assert.deepEqual(painted, [2]);
  assert.ok(frameReady(canvas, last));
  assert.equal(queue.length, 0);
});

test("brush clips at edges, supports erasing and counts only changed pixels", () => {
  const pixels = new Uint8Array(12);
  assert.equal(paintMask(pixels, 4, [0.4, 0.2], 1, 1), 3);
  assert.deepEqual([...pixels], [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
  assert.equal(paintMask(pixels, 4, [0, 0], 1, 1), 0);
  assert.equal(paintMask(pixels, 4, [0, 0], 0, 0), 1);
  assert.throws(() => paintMask(pixels, 5, [1, 1], 1, 1), /mask/);
  assert.throws(() => paintMask(pixels, 4, [4, 0], 1, 1), /mask/);
  assert.throws(() => paintMask(pixels, 4, [0, 0], 1, 2), /mask/);
});

test("3D keys ignore a moving 2D slice but retain camera orientation and slab", () => {
  const options = { series: 0, start: 1, end: 10, patientOrientation: true };
  for (const plane of ["mip", "mesh", "volume"]) {
    const draw = (i) => renderCommand(plane, options, i, 512, [0, 0]);
    assert.equal(draw(1), draw(2));
    assert.equal(JSON.parse(draw(2)).patient_orientation, true);
    assert.equal(JSON.parse(draw(2)).start, 1);
  }
  assert.equal(
    JSON.parse(renderCommand("axial", options, 4, 0, [0, 0])).index,
    4,
  );
});

test("slice stepping, anchored zoom and projection coordinates agree on the focus", async () => {
  const { stepSlice, zoomAt, projectVoxel } =
    await import("@openhealth/imaging/dicom");
  const series = { stack: true, dims: [5, 7, 9], spacing: [1, 2, 3] };
  const focus = [2, 3, 4];
  assert.deepEqual(stepSlice(series.dims, focus, "coronal", 10), [2, 6, 4]);
  assert.deepEqual(stepSlice(series.dims, focus, "sagittal", -8), [0, 3, 4]);
  assert.deepEqual(zoomAt({ pan: [10, 20], zoom: 1 }, [50, 50], 2), {
    pan: [-30, -10],
    zoom: 2,
  });
  assert.deepEqual(projectVoxel(series, focus, [30, 45], 512), [256, 256]);
  assert.equal(projectVoxel(series, focus, [0, 0], 512, 5, 6), null);
  assert.ok(projectVoxel(series, [2, 3, 6], [0, 0], 512)[1] < 256);
});

test("sphere edits retain the center for undo and skip unchanged strokes", async () => {
  const history = [];
  const editor = new MaskEditor(async (cmd, bytes) => {
    history.push([cmd, bytes]);
    return history.length === 2 ? new Uint8Array() : Uint8Array.of(1, 0);
  }, 2);
  const center = [2, 3, 4];
  await editor.sphere(center, 3);
  center[2] = 50;
  assert.equal(await editor.sphere(center, 3), false);
  assert.equal(editor.revision, 1);
  await editor.undo();
  assert.deepEqual(history[2][0].voxel, [2, 3, 4]);
  assert.deepEqual(history[2][1], Uint8Array.of(1, 0));
});

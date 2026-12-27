import type { Point, Triple } from "./types.js";
import type { SlicePlane } from "./views.js";

type Target =
  | { op: "set_segment_plane"; plane: SlicePlane; index: number }
  | { op: "segment_brush"; voxel: Triple; radius_mm: number; erase: boolean };
type Edit = { target: Target; bytes: Uint8Array };
type Request = (command: object, bytes?: Uint8Array) => Promise<Uint8Array>;

// Own one series in one session. The engine atomically returns the previous
// plane on a swap, so a failed request never consumes a history entry.
export class MaskEditor {
  private readonly past: Edit[] = [];
  private readonly future: Edit[] = [];
  private busy = false;
  private version = 0;
  private used = 0;

  constructor(
    private readonly request: Request,
    private readonly series: number,
    private readonly maxBytes = 16 * 1024 * 1024,
  ) {
    if (!Number.isSafeInteger(maxBytes) || maxBytes < 0) throw Error("limit");
  }
  get revision() {
    return this.version;
  }
  get canUndo() {
    return this.past.length > 0;
  }
  get canRedo() {
    return this.future.length > 0;
  }

  read(plane: SlicePlane, index: number) {
    return this.request({
      op: "segment_plane",
      series: this.series,
      plane,
      index,
    });
  }
  replace(plane: SlicePlane, index: number, bytes: Uint8Array) {
    // Callers can keep drawing while the worker applies this snapshot.
    return this.swap(
      {
        target: { op: "set_segment_plane", plane, index },
        bytes: new Uint8Array(bytes),
      },
      undefined,
      this.past,
    );
  }
  // Radius is in physical millimetres, even on anisotropic stacks.
  sphere(voxel: Triple, radiusMm: number, erase = false) {
    return this.swap(
      {
        target: {
          op: "segment_brush",
          voxel: [...voxel],
          radius_mm: radiusMm,
          erase,
        },
        bytes: new Uint8Array(),
      },
      undefined,
      this.past,
    );
  }
  undo() {
    return this.swap(this.past.at(-1), this.past, this.future);
  }
  redo() {
    return this.swap(this.future.at(-1), this.future, this.past);
  }

  private async swap(
    edit: Edit | undefined,
    from: Edit[] | undefined,
    to: Edit[],
  ) {
    if (this.busy) throw Error("busy");
    if (!edit) return false;
    this.busy = true;
    try {
      const { target, bytes } = edit;
      const previous = await this.request(
        { ...target, series: this.series },
        bytes.slice(),
      );
      if (!from && target.op === "segment_brush" && previous.length === 0)
        return false;
      if (
        !from &&
        target.op === "set_segment_plane" &&
        previous.length === bytes.length &&
        previous.every((v, i) => v === bytes[i])
      )
        return false;
      if (from) {
        from.pop();
        this.used -= bytes.length;
      } else {
        for (const redo of this.future) this.used -= redo.bytes.length;
        this.future.length = 0;
      }
      to.push({ target, bytes: previous });
      this.used += previous.length;
      while (
        (this.used > this.maxBytes || this.past.length > 256) &&
        this.past.length
      )
        this.used -= this.past.shift()!.bytes.length;
      this.version++;
      return true;
    } finally {
      this.busy = false;
    }
  }
}

// Paint or erase one clipped disk on a local display plane. Submit the
// accumulated pixels once per stroke, not on every pointer event.
export function paintMask(
  pixels: Uint8Array,
  width: number,
  [x, y]: Point,
  radius: number,
  value: 0 | 1,
) {
  const height = pixels.length / width;
  if (
    !Number.isSafeInteger(width) ||
    width < 1 ||
    !Number.isSafeInteger(height) ||
    height < 1 ||
    !Number.isFinite(x) ||
    !Number.isFinite(y) ||
    x < 0 ||
    y < 0 ||
    x >= width ||
    y >= height ||
    !Number.isFinite(radius) ||
    radius < 0 ||
    (value !== 0 && value !== 1)
  )
    throw Error("mask");
  const cx = Math.floor(x),
    cy = Math.floor(y);
  let changed = 0;
  const left = Math.max(0, Math.ceil(cx - radius));
  const right = Math.min(width - 1, Math.floor(cx + radius));
  const top = Math.max(0, Math.ceil(cy - radius));
  const bottom = Math.min(height - 1, Math.floor(cy + radius));
  for (let j = top; j <= bottom; j++) {
    for (let i = left; i <= right; i++) {
      if ((i - cx) ** 2 + (j - cy) ** 2 > radius ** 2) continue;
      const k = j * width + i;
      if (pixels[k] === value) continue;
      pixels[k] = value;
      changed++;
    }
  }
  return changed;
}

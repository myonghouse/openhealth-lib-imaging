import { paintPixels } from "./rendering.js";
import type { Plane } from "./types.js";
export interface PixelSource {
  request(command: object): Promise<Uint8Array>;
}
type Command = {
  op: string;
  series: number;
  plane?: Plane;
  index?: number;
  peer?: number;
  segmented?: boolean;
  revision?: number;
  mask?: boolean;
  projection?: string;
  radius?: number;
  start?: number;
  end?: number;
  mip_range?: boolean;
  threshold?: number;
  upper?: number;
  patient_orientation?: boolean;
};
type Job = {
  source: PixelSource;
  command: Command;
  key: string;
  width: number;
  height: number;
};
function compatible(a: Job, b: Job) {
  if (a.source !== b.source) return false;
  const x = a.command,
    y = b.command;
  // Never substitute a different study, slice, overlay, or review region.
  return (
    x.op === "render" &&
    y.op === "render" &&
    x.series === y.series &&
    x.plane === y.plane &&
    x.index === y.index &&
    x.peer === y.peer &&
    x.segmented === y.segmented &&
    x.revision === y.revision &&
    x.mask === y.mask &&
    x.projection === y.projection &&
    x.patient_orientation === y.patient_orientation &&
    x.start === y.start &&
    x.end === y.end &&
    x.mip_range === y.mip_range &&
    x.threshold === y.threshold &&
    x.upper === y.upper &&
    x.radius === y.radius
  );
}
function identical(a: Job, b: Job) {
  return (
    a.source === b.source &&
    a.key === b.key &&
    a.width === b.width &&
    a.height === b.height
  );
}
export function frameReady(
  canvas: HTMLCanvasElement | null,
  key: string,
): canvas is HTMLCanvasElement {
  return (
    !!canvas &&
    canvas.width > 0 &&
    canvas.height > 0 &&
    canvas.dataset.rendered === key
  );
}
// At most one active draw and one replacement. Intermediate previews are never exportable.
export class FrameRenderer {
  private latest?: Job;
  private painted?: Job;
  private busy = false;
  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly fail: (message: string) => void,
    private readonly ready?: (current: boolean) => void,
  ) {}
  clear() {
    this.latest = this.painted = undefined;
    this.canvas.width = 0;
    delete this.canvas.dataset.rendered;
    this.ready?.(false);
  }
  render(source: PixelSource, key: string, width: number, height: number) {
    const c = this.canvas;
    let command: Command;
    try {
      command = JSON.parse(key);
      if (!command || typeof command.op !== "string") throw Error("Invalid frame command");
    } catch {
      this.clear();
      this.fail("Invalid frame command");
      return () => {};
    }
    const job: Job = { source, key, width, height, command };
    this.latest = job;
    if (!this.painted || !compatible(this.painted, job))
      c.style.visibility = "hidden";
    delete c.dataset.rendered;
    this.ready?.(false);
    if (!this.busy) void this.draw(job);
    return () => {
      if (this.latest !== job) return;
      this.latest = undefined;
      if (c.dataset.rendered === job.key) {
        delete c.dataset.rendered;
        this.ready?.(false);
      }
    };
  }
  private async draw(job: Job) {
    this.busy = true;
    const c = this.canvas;
    try {
      const bytes = await job.source.request(job.command);
      const latest = this.latest;
      if (!latest || (!identical(job, latest) && !compatible(job, latest)))
        return;
      // A → B → A while the first request is pending needs just one draw.
      if (identical(job, latest)) job = latest;
      paintPixels(c, bytes, job.width, job.height);
      this.painted = job;
      c.style.visibility = "visible";
      if (latest === job) {
        c.dataset.rendered = job.key;
        this.ready?.(true);
      }
    } catch (e) {
      if (this.latest === job) {
        c.width = 0;
        delete c.dataset.rendered;
        this.painted = undefined;
        this.fail(String(e));
      }
    } finally {
      this.busy = false;
      const pending = this.latest;
      if (pending && pending !== job) void this.draw(pending);
    }
  }
}

// One instance per immutable study. Segmentation edits are never cached.
export function cachedSlices(source: PixelSource, limit = 24 * 1024 * 1024): PixelSource {
  if (!Number.isSafeInteger(limit) || limit < 0) throw Error("cache budget");
  const entries = new Map<string, Uint8Array>();
  let used = 0;
  return {
    async request(command) {
      const c = command as Command;
      if (c.op !== "render" || c.segmented || c.mask ||
          !["axial", "coronal", "sagittal"].includes(c.plane ?? ""))
        return source.request(command);
      const key = JSON.stringify(command);
      const hit = entries.get(key);
      if (hit) {
        entries.delete(key);
        entries.set(key, hit);
        return hit;
      }
      const bytes = await source.request(command);
      if (bytes.byteLength && bytes.byteLength <= limit && !entries.has(key)) {
        while (entries.size && (used + bytes.byteLength > limit || entries.size >= 32)) {
          const first = entries.keys().next().value!;
          used -= entries.get(first)!.byteLength;
          entries.delete(first);
        }
        entries.set(key, bytes);
        used += bytes.byteLength;
      }
      return bytes;
    },
  };
}

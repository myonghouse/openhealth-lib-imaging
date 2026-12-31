import { axes, clamp, type Point, type Triple, type Series } from "./types.js";
import type { SlicePlane } from "./views.js";

export type Viewport = { pan: Point; zoom: number };

// The anchor is measured in CSS pixels from the viewport center.
export function zoomAt(
  { pan, zoom }: Viewport,
  anchor: Point,
  factor: number,
): Viewport {
  if (!(
    factor > 0 &&
    Number.isFinite(factor) &&
    zoom > 0 &&
    Number.isFinite(zoom)
  ))
    throw Error("zoom");
  const next = clamp(zoom * factor, 12, 0.25);
  const translate = (k: number) =>
    anchor[k] - ((anchor[k] - pan[k]) * next) / zoom;
  return { pan: [translate(0), translate(1)], zoom: next };
}

export function stepSlice(
  dims: Triple,
  focus: Triple,
  plane: SlicePlane,
  delta: number,
): Triple {
  if (!Number.isSafeInteger(delta)) throw Error("slice");
  const axis = axes[plane][2];
  const next: Triple = [...focus];
  next[axis] = clamp(focus[axis] + delta, dims[axis] - 1);
  return next;
}

// Index controls operate in source-grid coordinates independent of camera rotation.
export function setVoxelAxis(dims: Triple, focus: Triple, axis: number, value: number): Triple {
  if (![0,1,2].includes(axis) || !Number.isSafeInteger(value)) throw Error("voxel");
  const next: Triple = [...focus];
  next[axis] = clamp(value, dims[axis] - 1);
  return next;
}

export type Landmark = { id: number; voxel: Triple; label: string };

// Project source-grid landmarks onto the standard volume, MIP and mesh camera.
// This is an overlay, not a depth test. A point can be behind a visible surface.
export function projectVoxel(
  series: Pick<Series, "dims" | "spacing" | "stack">,
  voxel: Triple,
  camera: Point,
  size: number,
  start = 0,
  end = series.dims[2] - 1,
): Point | null {
  const { dims, spacing } = series;
  if (
    !series.stack ||
    start < 0 ||
    end >= dims[2] ||
    start > end ||
    !voxel.every((p, k) => Number.isInteger(p) && p >= 0 && p < dims[k])
  )
    throw Error("geometry");
  if (voxel[2] < start || voxel[2] > end) return null;
  const [yaw, pitch] = camera.map((deg) => (deg * Math.PI) / 180);
  const span = Math.hypot(...dims.map((n, k) => n * spacing[k]));
  const scale = size / (span * 0.79);
  const x = (voxel[0] - (dims[0] - 1) / 2) * spacing[0];
  const y = (voxel[1] - (dims[1] - 1) / 2) * spacing[1];
  const z = (voxel[2] - (start + end) / 2) * spacing[2];
  const u = Math.cos(yaw) * x - Math.sin(yaw) * y;
  const v =
    -Math.sin(pitch) * (Math.sin(yaw) * x + Math.cos(yaw) * y) -
    Math.cos(pitch) * z;
  return [size / 2 + scale * u, size / 2 + scale * v];
}

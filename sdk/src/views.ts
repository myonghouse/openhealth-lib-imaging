import {
  axes,
  type Plane,
  type Point,
  type Series,
  type Triple,
} from "./types.js";

export type SlicePlane = keyof typeof axes;
type Geometry = Pick<Series, "dims" | "stack" | "video">;

// Keep a single source voxel across view changes. Projection pixels do not
// identify a unique depth, so preserve that voxel until a slice is picked.
export function viewGeometry(
  series: Geometry,
  plane: Plane,
  focus: Triple,
  size = 512,
) {
  const { dims, stack, video } = series;
  if (video || (!stack && plane !== "axial")) throw Error("geometry");
  if (
    !dims.every(
      (n, i) =>
        Number.isSafeInteger(n) &&
        n > 0 &&
        Number.isSafeInteger(focus[i]) &&
        focus[i] >= 0 &&
        focus[i] < n,
    )
  )
    throw Error("point");
  if (plane === "volume" || plane === "mesh" || plane === "mip") {
    if (!Number.isInteger(size) || size < 64 || size > 1024)
      throw Error("size");
    return { plane, index: 0, width: size, height: size, point: null };
  }
  const [u, v, a] = axes[plane];
  const point: Point = [focus[u], v === 2 ? dims[v] - 1 - focus[v] : focus[v]];
  return { plane, index: focus[a], width: dims[u], height: dims[v], point };
}

export function sliceVoxel(
  series: Geometry,
  plane: SlicePlane,
  index: number,
  [x, y]: Point,
): Triple {
  const [u, v, a] = axes[plane];
  const voxel: Triple = [0, 0, 0];
  voxel[a] = index;
  voxel[u] = Math.floor(x);
  voxel[v] = v === 2 ? series.dims[v] - 1 - Math.floor(y) : Math.floor(y);
  viewGeometry(series, plane, voxel);
  return voxel;
}

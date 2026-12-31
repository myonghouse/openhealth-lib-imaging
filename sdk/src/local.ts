import { frameReady } from "./frames.js";

export async function encodeCanvas(canvas: HTMLCanvasElement, key: string, format: "png" | "webp") {
  if (!key || !frameReady(canvas, key)) throw Error("Wait for rendering to finish");
  const mime = "image/" + format;
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, mime, format === "webp" ? 0.98 : undefined));
  if (!blob || blob.type !== mime || !blob.size) throw Error("Cannot encode " + format);
  return blob;
}

type Info = { key: string; modality: string; dims: [number, number, number] };
type Group = { files: File[]; frames: number; bytes: number; voxels: number; label: string };

// Never pass arbitrary folder contents to the archive reader.
function candidate(b: Uint8Array) {
  const magic = (i: number) => b[i] === 68 && b[i + 1] === 73 && b[i + 2] === 67 && b[i + 3] === 77;
  if (magic(128) || magic(0)) return true;
  if (b.length < 8) return false;
  const little = b[0] === 8 && b[1] === 0;
  const big = b[0] === 0 && b[1] === 8;
  const explicit = b[4] >= 65 && b[4] <= 90 && b[5] >= 65 && b[5] <= 90;
  return (little && (explicit || (b[6] === 0 && b[7] === 0))) || (big && explicit);
}

export async function indexFolder(files: File[], inspect: (bytes: Uint8Array) => Promise<Info>,
  progress: (done: number) => void, signal: AbortSignal) {
  const groups: Group[] = [];
  const current = new Map<string, Group>();
  let skipped = 0;
  for (const [i, file] of files.entries()) {
    signal.throwIfAborted();
    if (i % 20 === 0) progress(i);
    if (!file.size || file.size > 128 * 1024 * 1024) { skipped++; continue; }
    let info: Info;
    try {
      const head = new Uint8Array(await file.slice(0, 65536).arrayBuffer());
      if (!candidate(head)) { skipped++; continue; }
      signal.throwIfAborted();
      try {
        info = await inspect(head);
      } catch (e) {
        if (!(e instanceof Error) || !["dicom", "not_image"].includes(e.message) || file.size <= 65536) throw e;
        signal.throwIfAborted();
        info = await inspect(new Uint8Array(await file.arrayBuffer()));
      }
    } catch (e) {
      signal.throwIfAborted();
      const skip = e instanceof DOMException
        ? ["NotReadableError", "NotFoundError"].includes(e.name)
        : e instanceof Error && ["dicom", "not_image", "limit"].includes(e.message);
      if (!skip) throw e;
      skipped++;
      continue;
    }
    if (!Array.isArray(info.dims) || info.dims.length !== 3 ||
        !info.dims.every(n => Number.isSafeInteger(n) && n > 0 && n <= 8192)) {
      skipped++;
      continue;
    }
    const [w,h,d] = info.dims;
    const voxels = w*h*d;
    if (d > 4096 || voxels > 32 * 1024 * 1024) { skipped++; continue; }
    const key = info.key || "single-" + i;
    let group = current.get(key);
    if (!group || group.bytes + file.size > 126 * 1024 * 1024 || group.frames + d > 4096 || group.voxels + voxels > 128 * 1024 * 1024) {
      group = { files: [], frames: 0, bytes: 0, voxels: 0, label: info.modality + " · " + w + "×" + h };
      current.set(key, group);
      groups.push(group);
    }
    group.files.push(file);
    group.frames += d;
    group.bytes += file.size;
    group.voxels += voxels;
  }
  signal.throwIfAborted();
  return { groups, skipped };
}

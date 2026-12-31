import init, { Imaging } from "../../dist/wasm/imaging.js";
const ready = init();
let engine;
self.onmessage = async ({ data: { id, command, bytes } }) => {
  try {
    await ready;
    engine ??= new Imaging();
    const out = command.op === "connected_mask" ? connectedMask(command) : engine.execute(
      JSON.stringify(command),
      bytes ?? new Uint8Array(),
    );
    self.postMessage({ id, out }, [out.buffer]);
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
};

// Six-connected intensity selection on the original grid. Never change source pixels.
function connectedMask({ series, dims, voxel, threshold, upper, remove }) {
  const [w,h,d] = dims;
  const plane = w*h, total = plane*d;
  if (dims.length !== 3 || !dims.every(v => Number.isSafeInteger(v) && v > 0 && v <= 8192) ||
      total > 64*1024*1024 || voxel.length !== 3 ||
      !voxel.every((v,k)=>Number.isInteger(v) && v >= 0 && v < dims[k]) ||
      !Number.isFinite(threshold) || !Number.isFinite(upper) || threshold > upper)
    throw Error("Invalid selection or mask too large");
  const mask = new Uint8Array(total);
  const seed = voxel[0] + voxel[1]*w + voxel[2]*plane;
  const empty = new Uint8Array();
  for (let i=0; i<d; i++) {
    // Test the seed slice first to avoid a full scan for an out-of-range point.
    const index = (voxel[2]+i)%d;
    const bytes = engine.execute(JSON.stringify({op:"hu",series,index}),empty);
    if (bytes.length !== plane*4) throw Error("Invalid slice");
    const values = new Float32Array(bytes.buffer,bytes.byteOffset,plane);
    for (let p=0; p<plane; p++)
      if (values[p]>=threshold && values[p]<=upper) mask[index*plane+p]=1;
    if (!i && !mask[seed]) throw Error("Select a voxel inside the display range");
  }
  const stack = new Uint32Array(Math.min(total, 4*1024*1024));
  let count=0;
  function visit(p) {
    if (mask[p]!==1) return;
    if (count===stack.length) throw Error("Selection too complex");
    mask[p]=2;
    stack[count++]=p;
  }
  visit(seed);
  while (count) {
    const p=stack[--count], x=p%w, local=p%plane;
    if (x) visit(p-1);
    if (x+1<w) visit(p+1);
    if (local>=w) visit(p-w);
    if (local+w<plane) visit(p+w);
    if (p>=plane) visit(p-plane);
    if (p+plane<total) visit(p+plane);
  }
  let kept=0;
  for (let i=0;i<total;i++) {
    mask[i] = +(mask[i]===(remove ? 1 : 2));
    kept += mask[i];
  }
  if (!kept) throw Error("No other in-range voxels remain");
  return engine.execute(JSON.stringify({op:"segment",series}),mask);
}

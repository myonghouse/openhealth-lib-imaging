import { open, link, unlink } from "node:fs/promises";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";

export async function publish(path, bytes, signal, cleanup = unlink) {
  const staging = join(dirname(path),".imaging-"+randomUUID()+".tmp");
  const f = await open(staging,"wx",0o600);
  try {
    try {
      await f.writeFile(bytes,{signal});
      await f.sync();
    } finally { await f.close(); }
    signal.throwIfAborted();
    await link(staging,path); // Atomic, fails if the destination already exists.
  } finally {
    // Linking publishes the result. Cleanup must not change that outcome or hide
    // the original error. Avoid logging paths or study data.
    try { await cleanup(staging); }
    catch { console.error("Imaging MCP could not remove a temporary result. Check the configured output directory."); }
  }
}

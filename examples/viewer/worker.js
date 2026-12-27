import init, { Imaging } from "../../dist/wasm/imaging.js";
const ready = init();
let engine;
self.onmessage = async ({ data: { id, command, bytes } }) => {
  try {
    await ready;
    engine ??= new Imaging();
    const out = engine.execute(
      JSON.stringify(command),
      bytes ?? new Uint8Array(),
    );
    self.postMessage({ id, out }, [out.buffer]);
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
};

// Explicit provider calls only. This module is not imported by the offline viewer.
import { maxRequestBytes, maxResultBytes, readRequest, readResult } from "./analysis.js";

export type AIConfig = {
  scope: "local" | "external";
  endpoint: string; // Complete URL, configured by the host, never a model/tool argument.
  apiKey?: string;
  timeoutMs?: number;
  allowExternal?: boolean;
};
export type CallOptions = { signal?: AbortSignal; confirmExternal?: boolean };
export const maxImageBytes = 8 * 1024 * 1024;

export function imageType(b: Uint8Array) {
  if (!b.length || b.length > maxImageBytes) throw Error("image_size");
  const sig = (at: number, ...v: number[]) => v.every((n,i) => b[at+i] === n);
  if (sig(0,137,80,78,71,13,10,26,10)) return "image/png";
  if (sig(0,255,216,255)) return "image/jpeg";
  if (sig(0,82,73,70,70) && sig(8,87,69,66,80)) return "image/webp";
  throw Error("image_format");
}

function base64(data: Uint8Array) {
  const parts: string[] = [];
  // Every non-final block contains a multiple of three bytes.
  for (let i=0;i<data.length;i+=24576)
    parts.push(btoa(String.fromCharCode(...data.subarray(i,i+24576))));
  return parts.join("");
}

function transport(config: AIConfig, fetcher: typeof fetch) {
  const {scope, apiKey, allowExternal, timeoutMs=60000} = config;
  let url: URL;
  try { url = new URL(config.endpoint); } catch { throw Error("endpoint"); }
  if (url.hostname === "localhost") url.hostname="127.0.0.1";
  const loopback = ["127.0.0.1","[::1]"].includes(url.hostname);
  if (url.username || url.password || url.search || url.hash ||
      !Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 300000 ||
      !(scope === "local" ? loopback && ["https:", "http:"].includes(url.protocol)
        : scope === "external" && url.protocol === "https:" && allowExternal === true))
    throw Error("provider_policy");
  return async (body: string | Uint8Array<ArrayBuffer>, type: string, limit: number, options: CallOptions) => {
    if (scope === "external" && options.confirmExternal !== true) throw Error("external_consent");
    const timeout = AbortSignal.timeout(timeoutMs);
    const signal = options.signal ? AbortSignal.any([options.signal,timeout]) : timeout;
    const headers: Record<string,string> = {"Content-Type":type, Accept:type};
    if (apiKey) headers.Authorization = "Bearer " + apiKey;
    let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
    let failure = "provider_error";
    try {
      signal.throwIfAborted();
      const response = await fetcher(url.href, {
        method:"POST", body, headers, signal, redirect:"error", credentials:"omit",
        referrerPolicy:"no-referrer", cache:"no-store",
      });
      reader = response.body?.getReader();
      if (!response.ok || !reader) throw Error();
      const tooBig = (): never => { failure="response_size"; throw Error(); };
      if (Number(response.headers.get("content-length")) > limit) tooBig();
      let output = new Uint8Array(Math.min(16384,limit));
      let length = 0;
      for (;;) {
        const {done,value} = await reader.read();
        if (done) break;
        const end = length + value.byteLength;
        if (end > limit) tooBig();
        if (end > output.length) {
          const next = new Uint8Array(Math.min(limit,Math.max(end,output.length*2)));
          next.set(output);
          output=next;
        }
        output.set(value,length);
        length=end;
      }
      return output.subarray(0,length);
    } catch {
      await reader?.cancel().catch(()=>{});
      throw Error(signal.aborted ? "cancelled_or_timeout" : failure);
    } finally {
      reader?.releaseLock();
    }
  };
}

export function visionAdapter(config: AIConfig & {model:string}, fetcher: typeof fetch = fetch) {
  const post = transport(config,fetcher);
  const model = config.model?.trim();
  if (!model || model.length > 200) throw Error("model");
  return async (image: Uint8Array, prompt: string, options: CallOptions = {}) => {
    if (!prompt.trim() || prompt.length > 4096) throw Error("prompt");
    const url = "data:" + imageType(image) + ";base64," + base64(image);
    const data = await post(JSON.stringify({
      model, stream:false, max_tokens:1024,
      messages:[{role:"user",content:[{type:"text",text:prompt},{type:"image_url",image_url:{url}}]}],
    }),"application/json",1024*1024,options);
    let text: unknown;
    try { text=JSON.parse(new TextDecoder().decode(data))?.choices?.[0]?.message?.content; }
    catch { throw Error("provider_response"); }
    if (typeof text !== "string" || !text.trim() || text.length > 16384) throw Error("provider_response");
    return {model, text};
  };
}

// Keep binary masks distinct from free-form multimodal output.
export function segmentationAdapter(config: AIConfig, fetcher: typeof fetch = fetch) {
  const post = transport(config,fetcher);
  return async (input: Uint8Array, options: CallOptions = {}) => {
    if (input.byteLength > maxRequestBytes) throw Error("request_size");
    const bytes = new Uint8Array(input);
    const {plan} = await readRequest(bytes);
    const packet = await post(bytes,"application/octet-stream",maxResultBytes,options);
    const result = await readResult(packet,plan);
    const actual = result.plan;
    if (actual.kind !== plan.kind || actual.start !== plan.start || actual.end !== plan.end ||
        actual.position.some((v,i)=>v!==plan.position[i])) throw Error("plan_mismatch");
    return {packet, result};
  };
}

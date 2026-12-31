// Documents remain opaque attachments. Never execute embedded content.
export type ReportEncoding = "utf-8" | "euc-kr" | "cp949" | "shift_jis" | "latin1";
export function importReport(bytes: Uint8Array, encoding?: ReportEncoding) {
  if (!bytes.length || bytes.length > 32 * 1024 * 1024) throw Error("size");
  const signature = String.fromCharCode(...bytes.subarray(0, 8));
  if (signature.startsWith("%PDF-")) return { kind: "pdf", bytes: new Uint8Array(bytes) } as const;
  if (signature.startsWith("{\\rtf")) return { kind: "rtf", bytes: new Uint8Array(bytes) } as const;
  if (!encoding && (signature.startsWith("\xff\xfe") || signature.startsWith("\xfe\xff"))) {
    const label = bytes[0] === 0xff ? "utf-16le" : "utf-16be";
    const text = new TextDecoder(label, { fatal: true }).decode(bytes);
    return { kind: "text", text, encoding: label } as const;
  }
  if (bytes.includes(0)) throw Error("binary");
  const decode = (label: ReportEncoding) => {
    if (label === "latin1") {
      let text = "";
      for (let i = 0; i < bytes.length; i += 8192)
        text += String.fromCharCode(...bytes.subarray(i, i + 8192));
      return text;
    }
    return new TextDecoder(label === "cp949" ? "euc-kr" : label, { fatal: true }).decode(bytes);
  };
  // Multiple legacy encodings can decode the same bytes. Preserve that ambiguity.
  const candidates = new Map<string, ReportEncoding>();
  for (const label of encoding ? [encoding] : ["utf-8", "euc-kr", "shift_jis"] as const) {
    try {
      const text = decode(label);
      if (encoding || label === "utf-8") return { kind: "text", text, encoding: label } as const;
      candidates.set(text, label);
    } catch (error) {
      if (encoding) throw error;
    }
  }
  if (candidates.size !== 1) throw Error("specify report encoding");
  const [text, label] = candidates.entries().next().value!;
  return { kind: "text", text, encoding: label } as const;
}

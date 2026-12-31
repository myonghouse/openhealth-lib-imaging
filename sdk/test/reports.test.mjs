import test from "node:test";
import assert from "node:assert/strict";
import { importReport } from "../dist/dicom.js";

test("report attachments and text", () => {
  const pdf = Buffer.from("%PDF-1.7");
  assert.equal(importReport(pdf).kind, "pdf");
  assert.equal(importReport(Buffer.from("{\\rtf1 test}")).kind, "rtf");
  assert.equal(importReport(Uint8Array.of(0xb0, 0xa1), "cp949").text, "가");
  assert.equal(importReport(Uint8Array.of(0x82, 0xa0), "shift_jis").text, "あ");
  assert.equal(importReport(Uint8Array.of(0xe9), "latin1").text, "é");
  assert.throws(() => importReport(Uint8Array.of(0, 1)));
});

test("UTF-16 byte order marks", () => {
  assert.equal(importReport(Uint8Array.of(255, 254, 65, 0)).text, "A");
  assert.equal(importReport(Uint8Array.of(254, 255, 0, 65)).text, "A");
});

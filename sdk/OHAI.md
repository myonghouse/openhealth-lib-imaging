# OHAI v1 · Offline CT analysis

This project-specific format exchanges numeric research inputs and binary masks. Standard DICOM SEG, SR, DICOMweb and FHIR resources use separate formats. No server or model is required to exchange files. The viewer does not automatically submit jobs or send images to a service.

**Treat both files as sensitive.** Requests contain source voxel values. The series reference is a stable, linkable fingerprint. Names, dates, original identifiers, free text and DICOM headers are excluded by the writer. OHAI does not provide de-identification, encryption, authentication or validation of a model's clinical accuracy. The SHA-256 trailer detects accidental changes. Use a trusted offline processing environment.

## Workflow

1. Open a portable axial CT stack in the viewer and choose **Export → AI mask**. Select lung, liver or nodule. The displayed inclusive interval is one-based. File coordinates are zero-based. Web Crypto must be available.
2. **Export AI request** downloads `openhealth-request.ohai`. The viewer reads the selected slices one at a time. This action does not run inference.
3. Run a trusted processor or use the [optional MCP bridge](../mcp/README.md). A processor reads the selected HU frames and writes a binary result using the same geometry, task, position and interval.
4. On the matching source series choose **Export → Import AI result**. The viewer validates the grid and fingerprint. The optional adapter also matches the original request plan. Only import trusted files. A nonempty mask is displayed separately and focuses a foreground voxel. Existing edits and active masks are protected.
5. Use **Restore** to remove the imported overlay. The source pixels remain unchanged.

## File layout

All multibyte binary fields use little-endian order. Slice and voxel coordinates are zero-based. The request and result have the same framing.

| Offset | Size | Value |
| --- | --- | --- |
| 0 | 4 | ASCII `OHAI` |
| 4 | 4 | Unsigned header length H, at most 16,384 bytes |
| 8 | H | UTF-8 JSON object |
| 8 + H | P | Exactly the payload length derived below |
| 8 + H + P | 32 | Raw SHA-256 of all preceding bytes |

| Header field | Contract |
| --- | --- |
| protocol | `openhealth.dicom.ai/1` |
| type | `request` or `result` |
| reference | Copy the viewer's 64-character lowercase hex series fingerprint. It binds ordered instance identifiers and geometry, not pixel content. |
| dims | Positive integer [width, height, depth] of the full source stack. Limit 67,108,864 voxels. |
| spacing | Positive finite [dx, dy, dz] in mm. Preserve exact values. |
| kind | `lung`, `liver` or `nodule` |
| start, end | Inclusive axial interval within the full stack |
| position | Integer [x, y, z] crosshair in the full grid |
| candidates | Results only. Required array, empty unless kind is `nodule`. At most 20 entries. |

The geometry is the viewer's ordered CT grid with positive axis labels L, P and H and HU units. Never infer a world-space transform from these labels. The viewer requires a portable reference. Use the original source series to position a mask in patient space.

Let N = width × height × (end − start + 1). Voxel offset i = ((z − start) × height + y) × width + x.

- Request payload is 4 × N bytes of finite float32 HU values. N is at most 16,777,216. Reduce the selected interval for larger inputs.
- Result payload is ceil(N / 8) bytes. Set bit (i % 8) of byte floor(i / 8) for each foreground voxel. Unused high bits in the last byte must be zero. The viewer fills other slices with zero. Each result replaces a whole mask. Partial results are not merged.
- Each candidate contains `position` as an integer XYZ triple on a foreground voxel, `diameter` in mm greater than zero and at most 500, and `score` as a finite raw model value. The score can be negative and is not a probability.
- Use exactly the listed fields. A result carries no model credentials, executable model, patient information fields or arbitrary annotations. Record model version and provenance separately.

## TypeScript integration

```ts
import { readRequest, writeResult } from "@openhealth/imaging/analysis";

export async function processFile(
  file: Uint8Array,
  infer: (hu: DataView, plan: Awaited<ReturnType<typeof readRequest>>["plan"]) => Promise<Uint8Array>,
) {
  const { plan, hu } = await readRequest(file);
  // Use hu.getFloat32(i * 4, true). Return a full-grid Uint8Array of zeros and ones.
  const mask = await infer(hu, plan);
  return writeResult(plan, mask);
}
```

## Rust integration

Use [the Rust adapter](../src/ohai.rs) with your own inference function. See [the binary interoperability fixture](../examples/ohai_interop.rs) for candidates.

```rust
use openhealth_imaging::ohai::{read_request, encode_result, Plan};

fn process_file(source: impl std::io::Read, infer: impl FnOnce(&Plan, Vec<f32>) -> Vec<u8>)
    -> Result<Vec<u8>, &'static str>
{
    let request = read_request(source)?;
    let mask = infer(&request.plan, request.hu().collect());
    encode_result(&request.plan, &mask, &[])
}
```

Read and write files in binary mode. A processor that resamples or crops data must map its output back onto the source grid. The viewer cannot detect a mislabeled mask whose metadata matches the original series.

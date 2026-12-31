# @openhealth/imaging

Framework-independent ESM modules for OpenHealth imaging clients. TypeScript declarations accompany the JavaScript output. The browser app imports the package source directly, so changes reach the development server without rebuilding a distribution.

| Entry point | Purpose |
| --- | --- |
| `@openhealth/imaging/dicom` | Typed series and view settings, plane-specific WASM commands, canvas presentation, thumbnail caching, camera controls, playback timing and pointer coordinates |
| `@openhealth/imaging/analysis` | [OHAI v1](OHAI.md) CT requests, binary masks, candidate validation and slice navigation. The repository includes an offline Rust adapter. |
| `@openhealth/imaging/anatomy` | WebGL 2 renderer, skeletal and muscular structure grouping, focus and visibility |

## Build and use

With Node.js and Rust stable available, from the SDK directory run `npm ci` and `npm test`. Run `npm pack` to create a local package for another client. Install the resulting archive in the consuming project. The library has no React runtime dependency.

```ts
import {
  FrameRenderer, renderCommand, frameReady,
  type Options, type PixelSource,
} from "@openhealth/imaging/dicom";

function presentAxial(
  canvas: HTMLCanvasElement, source: PixelSource, options: Options,
  slice: number, columns: number, rows: number, save: HTMLButtonElement,
) {
  const painter = new FrameRenderer(canvas, console.error, ready => {
    save.disabled = !ready;
  });
  const key = renderCommand("axial", options, slice, 0, [0, 0]);
  const cancel = painter.render(source, key, columns, rows);
  return { cancel, canExport: () => frameReady(canvas, key) };
}
```

Keep one painter per mounted canvas. On each update cancel the previous subscription and call `render` on the same painter. The source owns decoding and returns RGBA bytes for the command. The web app supplies a WASM worker. The decoder, clinical datasets and atlas model are separate from this package. An intermediate frame can remain visible during interaction. Only a matching completed command is valid for measurement or export.

### Switching views and editing masks

Keep the selected source voxel as `[x, y, z]`. Use `sliceVoxel(series, plane, index, point)` when the user picks a slice pixel. Pass the saved voxel to `viewGeometry(series, plane, voxel, size)` for the next plane's index, dimensions and crosshair. A projection has no unique depth and returns a null crosshair. Only stacks support coronal, sagittal and 3D views. The 2D planes and edits always use source-grid axes. Set `patientOrientation: true` in render options (`patient_orientation` in a raw command) to express the volume, MIP and mesh camera in DICOM patient coordinates. At zero yaw and pitch the patient’s left is on screen right and the head is up. This leaves the source orientation, mask and STL coordinates unchanged. The default camera follows the source grid.

Use one `MaskEditor` per series and session with a serialized request function. Recreate it after clearing or replacing the whole mask. A plane contains one byte per pixel in display order, 0 or 1. Reading an absent mask yields zeros. The first write creates a new mask without changing the source DICOM. History keeps up to 256 edits and 16 MiB of plane data by default. Await each operation and pass `segmented: true` and the current `revision` into the next render.

```ts
import { MaskEditor, paintMask } from "@openhealth/imaging/dicom";

const editor = new MaskEditor(request, seriesIndex);
const pixels = await editor.read("axial", slice);
paintMask(pixels, columns, [x, y], 3, 1); // radius in pixels, 0 erases
await editor.replace("axial", slice, pixels);
await editor.undo();
await editor.redo();
```

The underlying `segment_plane` and `set_segment_plane` commands take `series`, `plane` and `index`. Both return raw plane bytes. The write takes replacement bytes and returns the previous plane for undo. On Swift the corresponding methods are `segmentationPlane` and `replaceSegmentationPlane`.

### Navigation and 3D picking

`stepSlice` clamps the focus along the active slice axis. `zoomAt` keeps the pointer anchored while scaling a viewport. `projectVoxel` maps source-grid landmarks to a square 3D view with the default camera convention. It does not apply patient orientation or occlusion.

To find a source voxel, pass the completed 3D render command with `op: "pick"` and `points: [[x, y]]` in rendered pixel coordinates. The JSON response is a source voxel or null. Volume picks the first threshold hit, MIP picks the maximum, and mesh picks the nearest visible triangle rounded to the voxel grid. Ignore a pending result if the study or frame changed.

Use `await editor.sphere(voxel, radiusMm)` to paint and pass `true` as the third argument to erase. The native `segment_brush` operation accepts `voxel`, `radius_mm` (0–250) and `erase`. Its result contains the prior bytes inside the sphere in Z/Y/X traversal order, or zero bytes for an unchanged stroke. Send nonempty bytes back with the same geometry to restore them. The engine limits each stroke to 4 Mi voxels. Swift exposes `brushSegmentation`.

### Resources

Create one `ThumbnailCache` for each study and clear it when closing that study. The default budget is 4 MiB of RGBA data and pending reservations. Concurrent reads reuse pending requests even after eviction. Clearing detaches pending requests so their results cannot replace new entries.

For anatomy, pass the packed output from the Rust `anatomy` operation to `renderer(canvas, bytes)` on a dedicated canvas. Use `draw(view)` to display and `draw(view, [u, v])` for normalized top-left-origin picking. Replace visibility arrays when changing a view. Use one `createStructureSelector()` per atlas to reuse bounds across nonzero opacity changes. Pass immutable model arrays and apply `setLayerOpacity` to retain selection only while a selected material remains visible. Call `dispose()` on unmount. Recreate the renderer after WebGL context restoration.

The library targets browser visualization and research. It does not establish clinical accuracy or supply a standalone diagnostic system.

## Rust batch and archive tools

From the repository root, build both Rust tools and add them to this shell’s path.

```sh
cargo build --release --locked --manifest-path native/workbench/Cargo.toml
cargo build --release --locked --manifest-path native/archive/Cargo.toml
export PATH="$PWD/native/workbench/target/release:$PWD/native/archive/target/release:$PATH"
openhealth-workbench inspect input.dcm
openhealth-workbench diff input.dcm corrected.dcm
openhealth-workbench run input-folder new-folder --plan plan.json
openhealth-workbench verify new-folder
openhealth-workbench validate input-folder
openhealth-workbench dicomdir input-folder new-media-folder
openhealth-archive --help
```

Validation runs offline with dcmnorm logic checks. Full IOD conformance requires separate validation. Inspect and diff display original values. Use empty output paths. A batch expects DICOM instances and discards staged outputs on failure.

```json
{
  "format": "dcm",
  "edits": [
    {"action": "set", "path": "SeriesDescription", "value": "Research"},
    {"action": "clear", "path": "RequestAttributesSequence[0]/PatientName"}
  ],
  "remap_uids": true
}
```

Use `set`, `clear` or `delete` with a keyword or hexadecimal group and element. Explicitly supply a VR for new private elements. The UID option remaps study, series, SOP, referenced SOP and frame of reference identifiers within a run. Use `anonymize: true` for the Rust dicom-anonymization rule set. Review the output for residual identifiers in free text, embedded documents and pixels before sharing. `blackout` accepts arrays of [x, y, width, height] applied to every grayscale frame. The CLI accepts a Fernet key file via `--mapping-key` for the optional encrypted subject table. Keep the key separately. Sign with `--signing-key` and verify with `--public-key` using Ed25519 PEM files.

Supported formats include `dcm`, `nii.gz`, `png`, `tiff`, `gif`, `mp4`, `csv` (waveforms), `json` (structured content), `npy`, `pdf` and `stl` (encapsulated). Raster settings include `window` [low, high], `crop` [left, top, right, bottom], `resize` [width, height], `rotate` in degrees and `fps`. DICOM compression accepts `jls` or `j2k`. The spatial DICOM path handles classic grayscale CT/MR and 90-degree rotation increments. Use an independent step for NIfTI and specialty extraction.

Archive commands take a protocol (`dicomweb`, `orthanc`, `dimse`), action (`search`, `retrieve`, `store`, DIMSE `worklist`) and endpoint URL. Supply a JSON query file with `--query`, or retrieve one study with `--uid` and a new directory via `--path`. Store sends the selected files and may partially succeed if the archive rejects later objects. Check the archive before retrying. Loopback tests run with `cargo test --locked --manifest-path native/archive/Cargo.toml`.

### Radiology reports

`importReport(bytes, encoding?)` from the dicom entry point returns an owned
PDF or RTF attachment by signature, or decoded plain text. The caller associates
the result with a study. Signatures do not validate documents. Keep attachments
in a sandboxed viewer. Text recognizes UTF-16 byte order marks, defaults to UTF-8, then tries Korean and Japanese.
For ambiguous text or Latin-1 specify `cp949`, `euc-kr`, `shift_jis`, or
`latin1`. An explicit encoding overrides text detection.

The dicom entry point exports `encodeCanvas(canvas, key, "png" | "webp")`
for completed FrameRenderer frames and `indexFolder(files, inspect, progress, signal)`
for local file lists. Pass an inspect callback decoding the engine's folder_info
JSON response. Use export_raw for axial sample bytes. See [format details](../DICOM-SUPPORT.md).

See [AI adapter and MCP setup](../mcp/README.md) for the optional `@openhealth/imaging/ai` entry point.

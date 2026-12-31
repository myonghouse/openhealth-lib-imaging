# OpenHealth Imaging

[![Build](https://github.com/openhealth-fhir/openhealth-lib-imaging/actions/workflows/build.yml/badge.svg)](https://github.com/openhealth-fhir/openhealth-lib-imaging/actions/workflows/build.yml)

A standalone DICOM and 3D visualization library shared by [OpenHealth Web](https://github.com/openhealth-fhir/openhealth-web) and Apple clients. The Rust engine handles local image decoding, windowing, multi-planar reconstruction, projections, surface generation, segmentations, measurements and longitudinal review. The browser SDK also renders the skeletal and muscular atlas in WebGL 2.

| Interface | Entry point |
| --- | --- |
| Rust | [Imaging session](src/lib.rs) and [integration tests](tests/clinical.rs) |
| WebAssembly | [Minimal CT rendering and atlas example](scripts/test-wasm.mjs) |
| TypeScript | [DICOM, anatomy and analysis modules](sdk/README.md) |
| Rust adapter | [OHAI v1 protocol](sdk/OHAI.md) and [offline adapter](src/ohai.rs) |
| Swift and C | [ImagingSession](apple/Sources/OpenHealthImaging/ImagingSession.swift) and [C header](apple/include/OpenHealthImaging.h) |

## Build and test

Use Rust stable, wasm-pack and Node 24 with npm.

```sh
cargo test --locked
rustup target add wasm32-unknown-unknown
wasm-pack build --target web --release --out-dir dist/wasm --out-name imaging --no-pack
node scripts/test-wasm.mjs
npm ci --prefix sdk
npm test --prefix sdk
npm pack ./sdk
```

Install the resulting tarball in a JavaScript client. Load the WASM module once per worker and keep one serial owner per imaging session. The TypeScript package contains the presentation modules and OHAI specification. The WASM binary and atlas are separate resources.

## Local DICOM viewer

After the WASM and SDK builds above, run `node scripts/build-viewer.mjs` and open `dist/ImagingViewer.html` in Chrome. The file embeds the engine and starts on a synthetic CT. For development, `cargo run --locked --manifest-path native/workbench/Cargo.toml -- serve .` serves the example and built modules on loopback.

Open DICOM files and choose a series. Use MPR to synchronize the three orthogonal slices with the 3D view. Cine playback supports 0.25–4×. Use Metadata to inspect or edit a separate DICOM instance. See [workflow coverage](examples/viewer/FEATURES.md) and [batch tools](sdk/README.md#rust-batch-and-archive-tools). Click a slice or a 3D projection to locate a voxel. Scroll through slices, drag to orbit, Shift-drag to pan and Ctrl-scroll to zoom at the pointer. The 3D camera follows the source grid. A mark in the list returns to its slice. The ruler measures the distance between two voxel centers. The 3D brush and eraser apply one sphere per click. Toggle Mask to inspect the segmentation and use Undo or Redo for brush history.

The example keeps edits and marks in memory. Reloading or switching studies discards them. It never writes to the source files. Locations on a MIP refer to the maximum along a ray and can differ from a visible surface. Projected marks remain visible through overlapping structures.

## Apple

Use macOS, Xcode and the iOS SDKs.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin x86_64-apple-darwin
bash scripts/apple.sh
```

Add the generated local package in `apple/` to Xcode. Alternatively, extract the Apple artifact from [Actions](https://github.com/openhealth-fhir/openhealth-lib-imaging/actions/workflows/build.yml) and use the included package with its XCFramework.

```swift
import OpenHealthImaging

let session = try ImagingSession()
_ = try await session.execute(#"{"op":"demo"}"#)
let rgba = try await session.execute(#"{"op":"render","plane":"axial","index":80,"center":50,"width":400}"#)
```

The [Z-Anatomy model](public/atlas/NOTICE.txt) is an educational reference distributed under CC BY-SA 4.0. The included tests use synthetic data. This software has not been clinically validated.

### Local import diagnostics

Run `cargo run --example audit -- DIRECTORY` to try each regular file independently
and print aggregate counts. Image means add and catalog succeeded. Metadata-only
objects may include DICOMDIR. This does not validate diagnostic accuracy or study
grouping. Use trusted local inputs.

Use the engine command `{"op":"header"}` for fast read-only metadata before
pixel data, including files truncated inside the pixel payload. It does not
recover missing tags or synthesize pixels. Full metadata and export still use
the complete parser. In addition to standard DICOM character sets, the reader
recognizes common Korean, Japanese and Latin-1 vendor labels when Specific
Character Set is the first dataset element after Part 10 file metadata.

See [DICOM import, export and reference comparison](DICOM-SUPPORT.md) for commands, formats, and limits.

## Optional AI integration

[Local and external AI adapters and stdio MCP](mcp/README.md) support image descriptions and validated [OHAI mask exchange](sdk/OHAI.md). No inference service is enabled by default.

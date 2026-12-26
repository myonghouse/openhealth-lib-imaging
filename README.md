# OpenHealth Imaging

[![Build](https://github.com/myonghouse/openhealth-lib-imaging/actions/workflows/build.yml/badge.svg)](https://github.com/myonghouse/openhealth-lib-imaging/actions/workflows/build.yml)

A standalone DICOM and 3D visualization library shared by [OpenHealth Web](https://github.com/myonghouse/openhealth-web) and Apple clients. The Rust engine handles local image decoding, windowing, multi-planar reconstruction, projections, surface generation, segmentations, measurements and longitudinal review. The browser SDK also renders the skeletal and muscular atlas in WebGL 2.

| Interface | Entry point |
| --- | --- |
| Rust | [Imaging session](src/lib.rs) and [integration tests](tests/clinical.rs) |
| WebAssembly | [Minimal CT rendering and atlas example](scripts/test-wasm.mjs) |
| TypeScript | [DICOM, anatomy and analysis modules](sdk/README.md) |
| Python | [OHAI v1 protocol](sdk/OHAI.md) and [offline adapter](sdk/python/ohai.py) |
| Swift and C | [ImagingSession](apple/Sources/OpenHealthImaging/ImagingSession.swift) and [C header](apple/include/OpenHealthImaging.h) |

## Build and test

Use Rust stable, wasm-pack, Node 24 with npm and Python 3.9 or later.

```sh
cargo test --locked
rustup target add wasm32-unknown-unknown
wasm-pack build --target web --release --out-dir dist/wasm --out-name imaging --no-pack
node scripts/test-wasm.mjs
npm ci --prefix sdk
npm test --prefix sdk
npm pack ./sdk
```

Install the resulting tarball in a JavaScript client. Load the WASM module once per worker and keep one serial owner per imaging session. The TypeScript package contains the presentation modules and Python adapter. The WASM binary and atlas are separate resources.

## Apple

Use macOS, Xcode and the iOS SDKs.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin x86_64-apple-darwin
bash scripts/apple.sh
```

Add the generated local package in `apple/` to Xcode. Alternatively, extract the Apple artifact from [Actions](https://github.com/myonghouse/openhealth-lib-imaging/actions/workflows/build.yml) and use the included package with its XCFramework.

```swift
import OpenHealthImaging

let session = try ImagingSession()
_ = try await session.execute(#"{"op":"demo"}"#)
let rgba = try await session.execute(#"{"op":"render","plane":"axial","index":80,"center":50,"width":400}"#)
```

The [Z-Anatomy model](public/atlas/NOTICE.txt) is an educational reference distributed under CC BY-SA 4.0. The included tests use synthetic data. This software has not been clinically validated.

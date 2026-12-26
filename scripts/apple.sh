#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0 IPHONEOS_DEPLOYMENT_TARGET=16.0
dest=apple/Artifacts
mkdir -p "$dest"
stage=$(mktemp -d "$dest/build.XXXXXX")
trap 'rm -rf "$stage"' EXIT
args=()
for target in aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --manifest-path Cargo.toml --target-dir target --release --lib --target "$target"
  if [[ "$target" == *ios* ]]; then
    args+=(-library "$PWD/target/$target/release/libopenhealth_imaging.a" -headers "$PWD/apple/include")
  fi
done
lipo -create target/{aarch64,x86_64}-apple-darwin/release/libopenhealth_imaging.a -output "$stage/libopenhealth_imaging.a"
xcodebuild -create-xcframework "${args[@]}" -library "$PWD/$stage/libopenhealth_imaging.a" \
  -headers "$PWD/apple/include" -output "$PWD/$stage/COpenHealthImaging.xcframework"
rm -rf "$dest/COpenHealthImaging.xcframework"
mv "$stage/COpenHealthImaging.xcframework" "$dest/"
for sdk in iphoneos iphonesimulator; do
  target=arm64-apple-ios16.0
  slice=ios-arm64
  if [[ "$sdk" == iphonesimulator ]]; then target+=-simulator; slice+=-simulator; fi
  xcrun swiftc -typecheck -target "$target" -sdk "$(xcrun --sdk "$sdk" --show-sdk-path)" \
    -I "$dest/COpenHealthImaging.xcframework/$slice/Headers" apple/Sources/OpenHealthImaging/*.swift
done
swift test --package-path apple

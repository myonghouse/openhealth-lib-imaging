#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
workspace=$(mktemp -d)
npm pack --silent ./sdk --pack-destination "$workspace"
cd "$workspace"
npm install --offline --ignore-scripts --no-audit --no-fund ./openhealth-imaging-*.tgz
node --input-type=module <<'JS'
import assert from "node:assert/strict";
import { segmentationAdapter, visionAdapter } from "@openhealth/imaging/ai";
import { orbit } from "@openhealth/imaging/dicom";
import { initial } from "@openhealth/imaging/anatomy";
import { protocol } from "@openhealth/imaging/analysis";
assert.equal(typeof visionAdapter, "function");
assert.equal(typeof segmentationAdapter, "function");
assert.equal(protocol, "openhealth.dicom.ai/1");
assert.deepEqual(orbit([170, 0], 20), [-170, 0]);
assert.equal(initial.cut, 100);
JS

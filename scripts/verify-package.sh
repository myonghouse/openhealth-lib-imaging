#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
workspace=$(mktemp -d)
npm pack --silent ./sdk --pack-destination "$workspace"
cd "$workspace"
npm install --offline --ignore-scripts --no-audit --no-fund ./openhealth-imaging-*.tgz
node --input-type=module <<'JS'
import assert from "node:assert/strict";
import { orbit } from "@openhealth/imaging/dicom";
import { initial } from "@openhealth/imaging/anatomy";
import { protocol } from "@openhealth/imaging/analysis";
assert.equal(protocol, "openhealth.dicom.ai/1");
assert.deepEqual(orbit([170, 0], 20), [-170, 0]);
assert.equal(initial.cut, 100);
JS
PYTHONPATH=node_modules/@openhealth/imaging/python python3 -B -c 'import ohai; assert ohai._PROTOCOL == "openhealth.dicom.ai/1"'

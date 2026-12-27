# DICOM workflow coverage

Compared with the [DCMage feature overview](https://dcmage.com/) and [workflow reference](https://docs.dcmage.com/). The browser and Rust tools have different entry points.

| Workflow | Implemented | Remaining |
| --- | --- | --- |
| Metadata | Browser keyword, numeric tag, VR and value search, nested text edits and copy export. CLI nested set, clear, delete, insertion, JSON diff and batch plans. | Browser editing for every VR, arbitrary sequence construction, full private dictionaries and character sets. |
| Viewing | Synchronized orthogonal planes, volume/MIP/mesh, voxel picking, windowing, cine at 0.25–4×, inversion, ROI statistics, value, angle, Cobb angle, ruler, linked marks, masks and undo. | GPU volume ray casting, full arrow and label editing, dedicated specialty viewers. |
| Privacy | CLI dicom-anonymization rules, per-run subject aliases, private tag removal, optional encrypted subject mapping, manual grayscale blackout rectangles. | Verified PS3.15 option sets, Safe Harbor and teaching policies, automatic face or text detection, cohort mapping reuse and policy preview. |
| Pixel processing | Single-frame grayscale CT/MR crop, resize and 90° rotation with geometry update. Raster windowing, crop, resize and rotation. | Enhanced multiframe spatial edits, full derived-object references and DICOM window baking. |
| Conversion | NIfTI for regular single-frame volumes, PNG, TIFF, GIF, MP4, lossless JPEG-LS and JPEG 2000, DICOMDIR, STL surfaces. | HTJ2K and complete series video assembly. |
| Specialty objects | Extract embedded PDF/STL, waveform samples, segmentation masks as NumPy arrays and structured sequences from SR, RTSTRUCT, SEG and presentation states as DICOM JSON. | Interactive waveform, pathology tile, RT planning and structured report workspaces. |
| Validation and restructuring | Offline DICOM logic checks, metadata comparison, selected UID remapping. | Full IOD validation, graph-aware split, merge, move, cross-object validation and repair. |
| Audit | Rust batch SHA-256 chain, JSON/CSV inventory, optional Ed25519 signature and verification. | Persistent browser activity journal, organization signing and cross-session history. |
| Archive | Orthanc REST, DICOMweb and DIMSE search, retrieve and store, DIMSE worklist query. | Live deployment verification, authenticated archive configuration UI, remote correction, IOCM and rollback. |
| Delivery | Offline HTML, Rust, SDK, Swift bindings and Rust CLI. | Standalone Mac and Windows installers, feedback and commercial account workflows. |

## Three adversarial review passes

1. **Metadata and failure recovery.** Synthetic nested identifiers, private elements, rollback on invalid input and re-reading derived objects exposed a missing transfer syntax after rebuilding file metadata. Fixed the header and checked series consistency and pixel round trips.
2. **Audit and geometry.** Removing a trailing log entry could leave a valid prefix. Added file inventory and CSV comparisons plus optional external signature verification. Tested changed pixels, altered CSV, truncated JSON and a mixed-series NIfTI rejection. An unsigned chain alone cannot prove origin.
3. **Viewer lifecycle.** Switching between two synthetic CT series discarded marks and mask undo history. Preserved series state and blocked switching during writes. Repeated the offline Chromium scenario with MPR, cine, windowing, four measurements, brush and a return to the first series. Also tested archive protocols against loopback servers.

Tests use synthetic objects. Profile completeness, real archive compatibility, diagnostic accuracy and clinical release readiness require separate validation.

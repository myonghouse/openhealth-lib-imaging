# openhealth-archive

Rust archive CLI and library. It supports Orthanc REST search, staged study retrieval, and instance storage; DICOMweb QIDO-RS search, WADO-RS study retrieval, and STOW-RS instance storage; plus DIMSE association, C-STORE, C-FIND, worklist query, and a C-GET receive path.

## CLI

```text
openhealth-archive <orthanc|dicomweb|dimse> <search|retrieve|store|worklist> <url> [--path PATH] [--query JSON_FILE] [--uid STUDY_UID] [--calling AE] [--called AE]
```

`retrieve` requires a valid study UID and a new output path whose parent already exists. It writes instances to a sibling staging directory, validates study and SOP UIDs, then renames the directory into place. `store` accepts one Part 10 DICOM file or a directory of files. Worklist is DIMSE-only. HTTP requests support HTTPS through rustls.

Examples:

```sh
cargo run -- orthanc search http://127.0.0.1:8042 --query filters.json
cargo run -- orthanc retrieve http://127.0.0.1:8042 --uid 1.2.840.10008.1 --path ./study
cargo run -- orthanc store http://127.0.0.1:8042 --path ./instances
cargo run -- dimse worklist dimse://127.0.0.1:11112 --query worklist.json
```

The CLI emits JSON results to stdout and errors to stderr. Retrieval negotiates explicit and implicit little-endian transfer syntaxes for the storage classes listed in `src/dimse.rs`. Store negotiates the input transfer syntax. Use a trusted network for plaintext DIMSE. HTTPS uses rustls with ring. The tests run against synthetic HTTP and DIMSE loopback peers.

## Build and test

```sh
cargo check -j1
cargo test -j1
```

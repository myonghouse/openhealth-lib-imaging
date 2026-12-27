use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_object::{open_file, FileMetaTableBuilder, InMemDicomObject};
use ed25519_dalek::{
    pkcs8::{spki::der::pem::LineEnding, EncodePrivateKey, EncodePublicKey},
    SigningKey,
};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

const LE: &str = "1.2.840.10008.1.2.1";
fn fixture() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("input");
    fs::create_dir(&dir).unwrap();
    for i in 0..3u16 {
        let mut ds:InMemDicomObject=dicom_json::from_value(json!({
  "00400275":{"vr":"SQ","Value":[{"00100010":{"vr":"PN","Value":[{"Alphabetic":"Nested^Identifier"}]}}]}
 })).unwrap();
        for (g, t, vr, s) in [
            (8, 22, VR::UI, "1.2.840.10008.5.1.4.1.1.2"),
            (8, 96, VR::CS, "CT"),
            (8, 32, VR::DA, "20241201"),
            (8, 48, VR::TM, "112200"),
            (16, 16, VR::PN, "Synthetic^Test"),
            (16, 32, VR::LO, "SUBJECT-A"),
            (25, 4097, VR::LO, "vendor-id"),
            (32, 13, VR::UI, "2.25.123"),
            (32, 14, VR::UI, "2.25.124"),
            (32, 16, VR::SH, "1"),
            (32, 17, VR::IS, "1"),
            (32, 55, VR::DS, r"1\0\0\0\1\0"),
            (40, 48, VR::DS, r"1\0.5"),
            (40, 4, VR::CS, "MONOCHROME2"),
        ] {
            ds.put_str(Tag(g, t), vr, s);
        }
        ds.put_str(Tag(8, 24), VR::UI, format!("2.25.13{i}"));
        ds.put_str(Tag(32, 19), VR::IS, (i + 1).to_string());
        ds.put_str(Tag(32, 50), VR::DS, format!(r"0\0\{}", i * 2));
        for (t, n) in [
            (2, 1u16),
            (16, 64),
            (17, 64),
            (256, 16),
            (257, 16),
            (258, 15),
            (259, 0),
        ] {
            ds.put(DataElement::new(
                Tag(40, t),
                VR::US,
                PrimitiveValue::from(n),
            ));
        }
        ds.put(DataElement::new(
            Tag(0x7fe0, 16),
            VR::OW,
            PrimitiveValue::U16((0..4096).map(|x| x + i).collect()),
        ));
        ds.with_meta(FileMetaTableBuilder::new().transfer_syntax(LE))
            .unwrap()
            .write_to_file(dir.join(format!("{i}.dcm")))
            .unwrap();
    }
    tmp
}
fn invoke(dir: &Path, args: &[&str], success: bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_openhealth-workbench"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn run(d: &Path, folder: &str, plan: Value) {
    fs::write(d.join("plan"), plan.to_string()).unwrap();
    invoke(d, &["run", "input", folder, "--plan", "plan"], true);
    invoke(d, &["verify", folder], true);
}
#[test]
fn anonymous_signed_inventory() {
    let tmp = fixture();
    let d = tmp.path();
    let key = SigningKey::from_bytes(&[9; 32]);
    fs::write(
        d.join("key"),
        key.to_pkcs8_pem(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    fs::write(
        d.join("pub"),
        key.verifying_key()
            .to_public_key_pem(LineEnding::LF)
            .unwrap(),
    )
    .unwrap();
    let map = fernet::Fernet::generate_key();
    fs::write(d.join("map"), &map).unwrap();
    fs::write(d.join("plan"), r#"{"anonymize":true}"#).unwrap();
    invoke(
        d,
        &[
            "run",
            "input",
            "out",
            "--plan",
            "plan",
            "--signing-key",
            "key",
            "--mapping-key",
            "map",
        ],
        true,
    );
    let verify = ["verify", "out", "--public-key", "pub"];
    invoke(d, &verify, true);
    let subjects = fernet::Fernet::new(&map)
        .unwrap()
        .decrypt(&fs::read_to_string(d.join("out/subjects.enc")).unwrap())
        .unwrap();
    assert!(String::from_utf8(subjects).unwrap().contains("SUBJECT-A"));
    let mut series = std::collections::HashSet::new();
    for n in 0..3 {
        let path = d.join(format!("out/{n:08}.dcm"));
        let b = fs::read(&path).unwrap();
        for token in [
            "Nested^Identifier",
            "SUBJECT-A",
            "vendor-id",
            "Synthetic^Test",
        ] {
            assert!(!String::from_utf8_lossy(&b).contains(token));
        }
        let ds = open_file(path).unwrap();
        series.insert(
            ds.element(Tag(32, 14))
                .unwrap()
                .to_str()
                .unwrap()
                .into_owned(),
        );
        assert_eq!(
            ds.meta().media_storage_sop_instance_uid(),
            ds.element(Tag(8, 24)).unwrap().to_str().unwrap()
        );
    }
    assert_eq!(series.len(), 1);
    fs::write(d.join("out/audit.csv"), "changed").unwrap();
    invoke(d, &verify, false);
    invoke(d, &["verify", "out"], false);
}
#[test]
fn edits_and_geometry() {
    let tmp = fixture();
    let d = tmp.path();
    run(
        d,
        "out",
        json!({"edits":[{"path":"RequestAttributesSequence[0]/PatientName","action":"set","value":"Edited"}],"crop":[2,4,10,12],"rotate":90}),
    );
    let ds = open_file(d.join("out/00000000.dcm")).unwrap();
    assert_eq!(
        ds.element(Tag(0x40, 0x275)).unwrap().items().unwrap()[0]
            .element(Tag(16, 16))
            .unwrap()
            .to_str()
            .unwrap(),
        "Edited"
    );
    for (tag, values) in [
        (Tag(32, 50), vec![4.5, 4., 0.]),
        (Tag(32, 55), vec![0., 1., 0., -1., 0., 0.]),
        (Tag(40, 48), vec![0.5, 1.]),
    ] {
        assert_eq!(ds.element(tag).unwrap().to_multi_float64().unwrap(), values);
    }
    let pixels = ds.element(Tag(0x7fe0, 16)).unwrap().to_bytes().unwrap();
    assert_eq!(pixels.len(), 128);
    assert_eq!(pixels[..2], 265u16.to_le_bytes());
}
#[test]
fn lossless_redaction_and_formats() {
    let tmp = fixture();
    let d = tmp.path();
    for codec in ["jls", "j2k"] {
        run(
            d,
            codec,
            json!({"compression":codec,"blackout":[[0,0,4,4]]}),
        );
        fs::write(d.join("render"), r#"{"format":"png"}"#).unwrap();
        invoke(
            d,
            &[
                "run",
                &format!("{codec}/00000000.dcm"),
                &format!("render-{codec}"),
                "--plan",
                "render",
            ],
            true,
        );
        let b = fs::read(d.join(codec).join("00000000.dcm")).unwrap();
        let decoded = dcmnorm::dicom_io::transcode_dicom_bytes(b, LE).unwrap();
        let ds = dicom_object::from_reader(decoded.as_slice()).unwrap();
        let bytes = ds.element(Tag(0x7fe0, 16)).unwrap().to_bytes().unwrap();
        assert_eq!(bytes[390..392], [0, 0]);
        assert_eq!(bytes[520..522], 260u16.to_le_bytes());
    }
    for f in ["png", "tiff", "gif", "mp4", "nii.gz", "npy"] {
        run(d, f, json!({"format":f}));
    }
    invoke(d, &["dicomdir", "input", "media"], true);
    assert!(open_file(d.join("media/DICOMDIR")).is_ok());
}
#[test]
fn rollback_and_truncation() {
    let tmp = fixture();
    let d = tmp.path();
    run(d, "out", json!({}));
    let path = d.join("out/audit.json");
    let mut log: Vec<Value> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    log.pop();
    fs::write(path, serde_json::to_vec(&log).unwrap()).unwrap();
    invoke(d, &["verify", "out"], false);
    let path = d.join("input/2.dcm");
    let mut ds = open_file(&path).unwrap();
    ds.put_str(Tag(32, 14), VR::UI, "2.25.999");
    ds.write_to_file(&path).unwrap();
    fs::write(d.join("plan"), r#"{"format":"nii.gz"}"#).unwrap();
    invoke(d, &["run", "input", "bad", "--plan", "plan"], false);
    fs::write(path, "invalid").unwrap();
    invoke(d, &["run", "input", "bad"], false);
    assert!(!d.join("bad").exists());
}

#[test]
fn extract_document_without_even_length_padding() {
    let tmp = fixture();
    let d = tmp.path();
    let mut ds = open_file(d.join("input/0.dcm")).unwrap();
    ds.put_str(Tag(0x42, 0x12), VR::LO, "application/pdf");
    ds.put(DataElement::new(
        Tag(0x42, 0x11),
        VR::OB,
        PrimitiveValue::from(b"%PDF-\0".to_vec()),
    ));
    ds.put(DataElement::new(
        Tag(0x42, 0x15),
        VR::UL,
        PrimitiveValue::from(5u32),
    ));
    ds.write_to_file(d.join("document.dcm")).unwrap();
    fs::write(d.join("plan"), r#"{"format":"pdf"}"#).unwrap();
    invoke(d, &["run", "document.dcm", "out", "--plan", "plan"], true);
    assert_eq!(fs::read(d.join("out/00000000.pdf")).unwrap(), b"%PDF-");
}

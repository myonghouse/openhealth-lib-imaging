//! Local, aggregate-only import diagnostics. Does not follow symlinks.
use openhealth_imaging::Imaging;
use std::{collections::BTreeMap, fs, path::Path};
fn visit(path: &Path, counts: &mut BTreeMap<&'static str, usize>) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            visit(&entry.path(), counts)?;
            continue;
        }
        if !ty.is_file() {
            continue;
        }
        let bytes = fs::read(entry.path())?;
        let mut engine = Imaging::new();
        let kind = if engine.execute(r#"{"op":"add"}"#, &bytes).is_ok()
            && engine.execute(r#"{"op":"catalog"}"#, &[]).is_ok()
        {
            "image"
        } else if let Ok(paths) = engine.execute(r#"{"op":"dicomdir"}"#, &bytes) {
            let refs: Vec<String> = serde_json::from_slice(&paths).unwrap();
            *counts.entry("directory references").or_default() += refs.len();
            "DICOMDIR"
        } else if engine.execute(r#"{"op":"metadata"}"#, &bytes).is_ok() {
            "metadata"
        } else if bytes.get(128..132) == Some(b"DICM") {
            "failed DICOM"
        } else {
            "other"
        };
        *counts.entry(kind).or_default() += 1;
    }
    Ok(())
}
fn main() {
    let mut counts = BTreeMap::new();
    visit(
        Path::new(&std::env::args_os().nth(1).expect("directory")),
        &mut counts,
    )
    .expect("audit failed");
    println!("{counts:?}");
}

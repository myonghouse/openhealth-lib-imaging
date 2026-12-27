use anyhow::{ensure, Context, Result};
use ed25519_dalek::{
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    Signature, Signer, SigningKey, VerifyingKey,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};

pub fn digest(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}
fn hash(entry: &Value) -> String {
    let mut entry = entry.clone();
    entry.sort_all_objects();
    format!("{:x}", Sha256::digest(entry.to_string()))
}
fn manifest(path: &Path) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(
        &json!({"audit.csv":digest(&path.join("audit.csv"))?,"audit.json":digest(&path.join("audit.json"))?}),
    )?)
}

#[derive(Default)]
pub struct Audit(Vec<Value>);
impl Audit {
    pub fn record(&mut self, source: Value, file: &Path, changes: Vec<String>) -> Result<()> {
        let previous = self.0.last().map_or(json!(""), |e| e["hash"].clone());
        let mut entry = json!({"source":source,"file":file.file_name().unwrap().to_str(),"sha256":digest(file)?,"changes":changes,"previous":previous});
        entry["hash"] = json!(hash(&entry));
        self.0.push(entry);
        Ok(())
    }
    pub fn finish(&self, dir: &Path, key: Option<&Path>) -> Result<String> {
        fs::write(dir.join("audit.json"), serde_json::to_vec(&self.0)?)?;
        let mut csv = csv::Writer::from_path(dir.join("audit.csv"))?;
        csv.write_record(FIELDS)?;
        for item in &self.0 {
            csv.write_record(FIELDS.map(|k| cell(&item[k])))?;
        }
        csv.flush()?;
        if let Some(key) = key {
            let key = SigningKey::from_pkcs8_pem(&fs::read_to_string(key)?)?;
            fs::write(dir.join("audit.sig"), key.sign(&manifest(dir)?).to_bytes())?;
        }
        verify(dir, None)
    }
}
const FIELDS: [&str; 6] = ["source", "file", "sha256", "changes", "previous", "hash"];
// Version 1 wrote lists as Python repr. Paths and digests are ASCII.
fn cell(v: &Value) -> String {
    match v {
        Value::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(|x| format!("'{}'", x.as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
pub fn verify(path: &Path, public: Option<&Path>) -> Result<String> {
    if let Some(key) = public {
        let key = VerifyingKey::from_public_key_pem(&fs::read_to_string(key)?)?;
        key.verify_strict(
            &manifest(path)?,
            &Signature::from_slice(&fs::read(path.join("audit.sig"))?)?,
        )?;
    }
    let log: Vec<Value> = serde_json::from_slice(&fs::read(path.join("audit.json"))?)?;
    ensure!(!log.is_empty(), "empty audit");
    let mut inventory = std::collections::BTreeSet::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        ensure!(item.file_type()?.is_file(), "invalid output");
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid name"))?;
        if !matches!(name.as_str(), "audit.json" | "audit.csv" | "audit.sig") {
            inventory.insert(name);
        }
    }
    let mut csv = csv::Reader::from_path(path.join("audit.csv"))?;
    ensure!(csv.headers()?.iter().eq(FIELDS), "audit columns");
    let mut rows = csv.records();
    let mut previous = String::new();
    for mut entry in log {
        let row = rows.next().context("missing CSV entry")??;
        ensure!(
            row.iter().eq(FIELDS.map(|k| cell(&entry[k]))),
            "CSV mismatch"
        );
        let file = entry["file"].as_str().context("missing filename")?;
        ensure!(
            inventory.remove(file)
                && entry["previous"] == previous
                && entry["sha256"] == digest(&path.join(file))?,
            "audit inventory or digest mismatch"
        );
        let expected = entry
            .as_object_mut()
            .context("entry")?
            .remove("hash")
            .context("missing hash")?;
        previous = hash(&entry);
        ensure!(expected == previous, "audit hash mismatch");
    }
    ensure!(
        rows.next().is_none() && inventory.is_empty(),
        "untracked outputs"
    );
    Ok(previous)
}

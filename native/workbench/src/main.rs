mod audit;
mod dataset;
mod pixels;
mod serve;
use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, ValueEnum};
use dataset::{attributes, Cohort};
use dcmnorm::dicom_io as io;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(about = "Offline DICOM workbench. Write batches only to new directories.")]
struct Args {
    #[arg(value_enum)]
    command: Command,
    source: PathBuf,
    destination: Option<PathBuf>,
    #[arg(long)]
    plan: Option<PathBuf>,
    #[arg(long)]
    public_key: Option<PathBuf>,
    #[arg(long)]
    signing_key: Option<PathBuf>,
    #[arg(long)]
    mapping_key: Option<PathBuf>,
}
#[derive(ValueEnum, Clone, Copy, PartialEq)]
enum Command {
    Inspect,
    Diff,
    Verify,
    Validate,
    Run,
    Dicomdir,
    Serve,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    action: String,
    path: String,
    vr: Option<String>,
    #[serde(default)]
    value: Value,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default = "default_format")]
    format: String,
    #[serde(default)]
    edits: Vec<Rule>,
    #[serde(default)]
    anonymize: bool,
    #[serde(default)]
    remap_uids: bool,
    #[serde(default)]
    blackout: Vec<[u32; 4]>,
    compression: Option<String>,
    window: Option<[f64; 2]>,
    crop: Option<[u32; 4]>,
    resize: Option<[u32; 2]>,
    rotate: Option<i32>,
    fps: Option<f64>,
}
fn default_format() -> String {
    "dcm".into()
}
impl Plan {
    fn spatial(&self) -> bool {
        self.crop.is_some() || self.rotate.is_some() || self.resize.is_some()
    }
    fn parse(path: Option<&Path>) -> Result<Self> {
        let raw: Value = match path {
            Some(path) => serde_json::from_slice(&fs::read(path)?)?,
            None => json!({}),
        };
        let plan: Self = serde_json::from_value(raw.clone())?;
        match plan.format.as_str() {
            "pdf" | "stl" | "csv" | "json" | "npy" | "nii.gz" => ensure!(
                raw.as_object().unwrap().len() == 1,
                "extract in a separate step"
            ),
            "dcm" => ensure!(
                plan.window.is_none() && plan.fps.is_none(),
                "raster options on DICOM"
            ),
            "png" | "tiff" | "gif" | "mp4" => {
                ensure!(plan.compression.is_none(), "compression requires DICOM")
            }
            _ => bail!("unsupported output format"),
        }
        Ok(plan)
    }
}
fn files(path: &Path) -> Result<Vec<PathBuf>> {
    fn visit(path: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
        if path.is_file() {
            paths.push(path.into());
            return Ok(());
        }
        let batch = path.join("audit.json").is_file() && path.join("audit.csv").is_file();
        if batch {
            audit::verify(path, None)?;
        }
        for e in fs::read_dir(path)? {
            let e = e?;
            if !e.file_type()?.is_symlink()
                && (!batch || e.path().extension().is_some_and(|x| x == "dcm"))
            {
                visit(&e.path(), paths)?;
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    visit(path, &mut paths)?;
    paths.sort();
    ensure!(!paths.is_empty(), "no DICOM input");
    Ok(paths)
}
fn dicomdir(paths: &[PathBuf], out: &Path) -> Result<()> {
    let mut entries = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let id = format!("{i:08}");
        fs::copy(path, out.join(&id))?;
        entries.push(io::DicomdirEntry::from_file(vec![id], path)?);
    }
    io::write_dicomdir(&entries, out.join("DICOMDIR"), &Default::default())?;
    Ok(())
}
fn batch(args: &Args, paths: &[PathBuf], dir: &Path) -> Result<String> {
    let plan = Plan::parse(args.plan.as_deref())?;
    let mut cohort = Cohort::default();
    let mut audit = audit::Audit::default();
    if plan.format == "nii.gz" {
        let out = dir.join("volume.nii.gz");
        let hashes = paths
            .iter()
            .map(|p| audit::digest(p))
            .collect::<Result<Vec<_>>>()?;
        pixels::volume(paths, &out)?;
        audit.record(json!(hashes), &out, vec![])?;
    } else {
        for (i, path) in paths.iter().enumerate() {
            let bytes = fs::read(path)?;
            let mut file = dicom_object::from_reader(bytes.as_slice())
                .with_context(|| format!("read instance {i}"))?;
            let before = attributes(&file)?;
            if !plan.blackout.is_empty()
                || plan.spatial()
                || matches!(plan.format.as_str(), "png" | "tiff" | "gif" | "mp4" | "npy")
            {
                pixels::prepare(&mut file)?;
            }
            cohort.process(&mut file, &plan)?;
            let out = dir.join(format!("{i:08}.{}", plan.format));
            if plan.format == "dcm" {
                if let Some(codec) = &plan.compression {
                    let syntax = match codec.as_str() {
                        "jls" => "1.2.840.10008.1.2.4.80",
                        "j2k" => "1.2.840.10008.1.2.4.90",
                        _ => bail!("unknown compression"),
                    };
                    let mut buf = Vec::new();
                    file.write_all(&mut buf)?;
                    fs::write(&out, io::transcode_dicom_bytes(buf, syntax)?)?;
                } else {
                    file.write_to_file(&out)?;
                }
                file = dicom_object::open_file(&out)?;
            } else {
                pixels::convert(&file, &plan, &out)?;
            }
            let after = attributes(&file)?;
            let mut changes: Vec<_> = before
                .keys()
                .chain(after.keys())
                .filter(|k| before.get(*k) != after.get(*k))
                .cloned()
                .collect();
            changes.sort();
            changes.dedup();
            use sha2::{Digest, Sha256};
            audit.record(
                json!(format!("{:x}", Sha256::digest(&bytes))),
                &out,
                changes,
            )?;
        }
    }
    if let Some(path) = &args.mapping_key {
        ensure!(
            !cohort.subjects.is_empty(),
            "mapping requires anonymization"
        );
        let key =
            fernet::Fernet::new(fs::read_to_string(path)?.trim()).context("invalid Fernet key")?;
        let mapping: Vec<_> = cohort
            .subjects
            .into_iter()
            .map(|((issuer, id), subject)| json!({"issuer":issuer,"id":id,"subject":subject}))
            .collect();
        let out = dir.join("subjects.enc");
        fs::write(&out, key.encrypt(&serde_json::to_vec(&mapping)?))?;
        audit.record(json!([]), &out, vec!["subject mapping".into()])?;
    }
    audit.finish(dir, args.signing_key.as_deref())
}
fn main() -> Result<()> {
    let args = Args::parse();
    let dest = || args.destination.as_deref().context("destination required");
    match args.command {
        Command::Serve => serve::run(&args.source)?,
        Command::Inspect => println!(
            "{}",
            serde_json::to_string_pretty(&attributes(&*dicom_object::open_file(&args.source)?)?)?
        ),
        Command::Diff => {
            let a = attributes(&*dicom_object::open_file(&args.source)?)?;
            let b = attributes(&*dicom_object::open_file(dest()?)?)?;
            let mut diff = json!({});
            for key in a.keys().chain(b.keys()) {
                if a.get(key) != b.get(key) {
                    diff[key] = json!([a.get(key), b.get(key)]);
                }
            }
            println!("{diff:#}");
        }
        Command::Verify => println!(
            "{}",
            audit::verify(&args.source, args.public_key.as_deref())?
        ),
        Command::Validate => {
            let mut errors = 0;
            for file in files(&args.source)? {
                let report = io::check_dicom_logic(&io::read_dicom_file(&file)?);
                errors += report.error_count();
                for finding in report.findings {
                    println!("{finding:?}");
                }
            }
            ensure!(errors == 0, "{errors} validation errors");
        }
        Command::Run | Command::Dicomdir => {
            let dest = dest()?;
            ensure!(!dest.try_exists()?, "output exists");
            let inputs = files(&args.source)?;
            let temp = tempfile::tempdir_in(
                dest.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )?;
            let stage = temp.path().join("result");
            fs::create_dir(&stage)?;
            let head = if args.command == Command::Run {
                Some(batch(&args, &inputs, &stage)?)
            } else {
                dicomdir(&inputs, &stage)?;
                None
            };
            ensure!(!dest.try_exists()?, "output exists");
            fs::rename(stage, dest)?;
            if let Some(hash) = head {
                println!("{hash}");
            }
        }
    }
    Ok(())
}

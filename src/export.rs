//! Original objects are supplied explicitly: viewing a study never pins source files.
use crate::{archive, metadata, Series};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};
use zip::{write::SimpleFileOptions, ZipWriter};

#[derive(Default)]
pub(super) struct Bundle {
    studies: BTreeMap<String, usize>,
    series: BTreeMap<(usize, String), usize>,
    records: Vec<Value>,
    skipped: usize,
    size: usize,
    zip: Option<ZipWriter<Cursor<Vec<u8>>>>,
}

impl Bundle {
    pub fn add(&mut self, bytes: &[u8]) -> Result<(), String> {
        archive::visit(bytes, &mut |b| self.object(b))
    }
    fn object(&mut self, b: &[u8]) -> Result<(), String> {
        if self.records.len() + self.skipped >= archive::ENTRIES - 1 {
            return Err("limit".into());
        }
        let Ok(obj) = metadata::open(b, true) else {
            self.skipped += 1;
            return Ok(());
        };
        let text = |name: &str| {
            obj.element_by_name(name)
                .ok()?
                .to_str()
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && s.len() <= 64)
        };
        // Do not copy a stale DICOMDIR, whose references point to the old layout.
        if text("SOPInstanceUID").is_none()
            || obj.meta().media_storage_sop_class_uid() == "1.2.840.10008.1.3.10"
        {
            self.skipped += 1;
            return Ok(());
        }
        let next_size = self.size.checked_add(b.len()).ok_or("limit")?;
        if next_size > archive::FILE.saturating_sub(2 << 20) {
            return Err("limit".into());
        }
        let ordinal = self.records.len() + 1;
        let group = |name| text(name).unwrap_or_else(|| format!("missing-{ordinal}"));
        let next = self.studies.len() + 1;
        let study = *self
            .studies
            .entry(group("StudyInstanceUID"))
            .or_insert(next);
        let next = self.series.len() + 1;
        let series = *self
            .series
            .entry((study, group("SeriesInstanceUID")))
            .or_insert(next);
        let number = text("InstanceNumber").and_then(|n| n.parse::<i32>().ok());
        let path = format!(
            "Study-{study:04}/Series-{series:04}/Image-{:06}-{ordinal:05}.dcm",
            number.unwrap_or_default()
        );
        let zip = self
            .zip
            .get_or_insert_with(|| ZipWriter::new(Cursor::new(Vec::new())));
        zip.start_file(
            &path,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .map_err(|_| "zip")?;
        zip.write_all(b).map_err(|_| "write")?;
        self.size = next_size;
        self.records
            .push(json!({"path":path,"instance":number,"bytes":b.len()}));
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let mut zip = self.zip.take().ok_or("empty")?;
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .map_err(|_| "zip")?;
        serde_json::to_writer_pretty(
            &mut zip,
            &json!({"version":1,"skipped":self.skipped,"objects":self.records}),
        )
        .map_err(|_| "write")?;
        let out = zip.finish().map_err(|_| "zip")?.into_inner();
        if out.len() > archive::FILE {
            return Err("limit".into());
        }
        Ok(out)
    }
}

pub(super) fn plane(series: &Series, index: usize, pgm: bool) -> Result<Vec<u8>, String> {
    let slice = series.slices.get(index).ok_or("index")?;
    let [w, h, _] = series.dims;
    if slice.rgb.is_some() || w == 0 || h == 0 || w.checked_mul(h) != Some(slice.pixels.len()) {
        return Err("grayscale".into());
    }
    let mut out = Vec::new();
    if pgm {
        out.reserve(slice.pixels.len() + 40);
        writeln!(out, "P5\n{w} {h}\n255").map_err(|_| "write")?;
    }
    let [center, width] = series.window;
    for (i, &p) in slice.pixels.iter().enumerate() {
        if pgm {
            let v = (((p - center) / width.max(1.) + 0.5).clamp(0., 1.) * 255.).round() as u8;
            out.push(if slice.padded(i) {
                0
            } else if series.inverse {
                255 - v
            } else {
                v
            });
        } else {
            write!(out, "{p}{}", if (i + 1) % w == 0 { '\n' } else { ' ' }).map_err(|_| "write")?;
            if out.len() > archive::FILE {
                return Err("limit".into());
            }
        }
    }
    Ok(out)
}

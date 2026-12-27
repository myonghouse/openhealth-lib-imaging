use crate::{
    dataset::{text, Cohort},
    Plan,
};
use anyhow::{bail, ensure, Context, Result};
use dcmnorm::dicom_io as io;
use dicom_core::{value::PrimitiveValue, DataElement, Tag, VR};
use dicom_object::{DefaultDicomObject as File, InMemDicomObject as Object};
use dicom_pixeldata::{ConvertOptions, ModalityLutOption, PixelDecoder};
use image::{imageops, DynamicImage, ImageBuffer, Luma, RgbImage};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn numbers<const N: usize>(ds: &Object, key: &str) -> Result<[f64; N]> {
    let values = ds.element_by_name(key)?.to_multi_float64()?;
    ensure!(values.iter().all(|x| x.is_finite()), "invalid geometry");
    values
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid {key}"))
}
fn ds_values(ds: &mut Object, tag: Tag, values: &[f64]) {
    ds.put_str(
        tag,
        VR::DS,
        values
            .iter()
            .map(|x| {
                format!("{x:.8}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\\"),
    );
}
fn region(plan: &Plan, w: u32, h: u32) -> Result<[u32; 4]> {
    let [x, y, r, b] = plan.crop.unwrap_or([0, 0, w, h]);
    ensure!(x < r && y < b && r <= w && b <= h, "invalid crop");
    if let Some([u, v]) = plan.resize {
        ensure!(
            u > 0 && v > 0 && u <= 65535 && v <= 65535 && u as u64 * v as u64 <= 1 << 24,
            "invalid resize"
        );
    }
    ensure!(
        plan.rotate.unwrap_or(0) % 90 == 0,
        "rotation must be a quarter turn"
    );
    Ok([x, y, r - x, b - y])
}
fn raw() -> ConvertOptions {
    ConvertOptions::new().with_modality_lut(ModalityLutOption::None)
}
fn spatial(
    ds: &mut File,
    plan: &Plan,
    cohort: &mut Cohort,
    values: Vec<f32>,
    w: u32,
    h: u32,
) -> Result<Vec<f32>> {
    ensure!(
        matches!(text(ds, "Modality")?.as_str(), "CT" | "MR")
            && ds
                .element_by_name("SharedFunctionalGroupsSequence")
                .is_err()
            && ds.element_by_name("ModalityLUTSequence").is_err(),
        "expected classic CT/MR"
    );
    let [x, y, cw, ch] = region(plan, w, h)?;
    let mut origin = numbers::<3>(ds, "ImagePositionPatient")?;
    let [a, b, c, d, e, f] = numbers(ds, "ImageOrientationPatient")?;
    let (mut u, mut v) = ([a, b, c], [d, e, f]);
    let [mut dy, mut dx] = numbers(ds, "PixelSpacing")?;
    let img = ImageBuffer::<Luma<f32>, _>::from_raw(w, h, values).context("invalid plane")?;
    let mut plane = imageops::crop_imm(&img, x, y, cw, ch).to_image();
    let [nw, nh] = plan.resize.unwrap_or([cw, ch]);
    let (sx, sy) = (dx * cw as f64 / nw as f64, dy * ch as f64 / nh as f64);
    for k in 0..3 {
        origin[k] +=
            u[k] * (x as f64 * dx + (sx - dx) * 0.5) + v[k] * (y as f64 * dy + (sy - dy) * 0.5);
    }
    (dx, dy) = (sx, sy);
    if plan.resize.is_some() {
        // imageops clamps floating pixels to 0..1. Normalize signed samples first.
        for p in plane.as_mut() {
            *p = (*p + 32768.) / 98304.;
        }
        plane = imageops::resize(&plane, nw, nh, imageops::FilterType::Triangle);
        for p in plane.as_mut() {
            *p = (*p * 98304. - 32768.).round();
        }
    }
    for _ in 0..plan.rotate.unwrap_or(0).rem_euclid(360) / 90 {
        for k in 0..3 {
            origin[k] += u[k] * dx * (plane.width() - 1) as f64;
        }
        (u, v) = (v, u.map(|x| -x));
        std::mem::swap(&mut dx, &mut dy);
        plane = imageops::rotate270(&plane);
    }
    ds_values(ds, Tag(32, 50), &origin);
    ds_values(ds, Tag(32, 55), &[u, v].concat());
    ds_values(ds, Tag(40, 48), &[dy, dx]);
    ds.put_str(Tag(8, 8), VR::CS, "DERIVED\\SECONDARY");
    let series = cohort.uid(format!("derived-{}", text(ds, "SeriesInstanceUID")?));
    ds.put_str(Tag(32, 14), VR::UI, series);
    for (element, n) in [(16, plane.height()), (17, plane.width())] {
        ds.put(DataElement::new(
            Tag(40, element),
            VR::US,
            PrimitiveValue::from(n as u16),
        ));
    }
    Ok(plane.into_raw())
}
// The default pixel decoder does not include JPEG-LS or JPEG 2000.
// Decode those streams only for operations requiring sample access.
pub fn prepare(ds: &mut File) -> Result<()> {
    if matches!(
        ds.meta().transfer_syntax(),
        "1.2.840.10008.1.2.4.80"
            | "1.2.840.10008.1.2.4.81"
            | "1.2.840.10008.1.2.4.90"
            | "1.2.840.10008.1.2.4.91"
    ) {
        let mut source = Vec::new();
        ds.write_all(&mut source)?;
        let native = io::transcode_dicom_bytes(source, "1.2.840.10008.1.2.1")?;
        *ds = dicom_object::from_reader(native.as_slice())?;
    }
    Ok(())
}
pub fn edit(ds: &mut File, plan: &Plan, cohort: &mut Cohort) -> Result<()> {
    let data = ds.decode_pixel_data()?;
    let (w, h, depth, bits) = (
        data.columns(),
        data.rows(),
        data.number_of_frames(),
        data.bits_allocated(),
    );
    ensure!(
        data.samples_per_pixel() == 1 && matches!(bits, 8 | 16),
        "expected monochrome 8/16-bit"
    );
    let mut values = data.to_vec_with_options::<f32>(&raw())?;
    drop(data);
    let inverse = text(ds, "PhotometricInterpretation")? == "MONOCHROME1";
    let black = values
        .iter()
        .copied()
        .reduce(if inverse { f32::max } else { f32::min })
        .context("no pixels")?;
    for &[x, y, bw, bh] in &plan.blackout {
        ensure!(
            bw > 0 && bh > 0 && bw <= w && bh <= h && x <= w - bw && y <= h - bh,
            "invalid blackout"
        );
        for frame in values.chunks_exact_mut(w as usize * h as usize) {
            for j in y..y + bh {
                let offset = j as usize * w as usize + x as usize;
                frame[offset..offset + bw as usize].fill(black);
            }
        }
    }
    if plan.format == "dcm" && plan.spatial() {
        ensure!(depth == 1, "expected one frame");
        values = spatial(ds, plan, cohort, values, w, h)?;
    }
    let pixels = if bits == 8 {
        PrimitiveValue::U8(values.into_iter().map(|x| x as i32 as u8).collect())
    } else {
        PrimitiveValue::U16(values.into_iter().map(|x| x as i32 as u16).collect())
    };
    ds.put(DataElement::new(
        Tag(0x7fe0, 16),
        if bits == 8 { VR::OB } else { VR::OW },
        pixels,
    ));
    ds.put_str(Tag(8, 24), VR::UI, io::generate_uid());
    ds.update_meta(|m| m.transfer_syntax = "1.2.840.10008.1.2.1".into());
    Ok(())
}

pub fn volume(paths: &[PathBuf], out: &Path) -> Result<()> {
    ensure!(paths.len() > 1, "need two slices");
    let first = dicom_object::open_file(&paths[0])?;
    let [a, b, c, d, e, f] = numbers(&first, "ImageOrientationPatient")?;
    let n = [b * f - c * e, c * d - a * f, a * e - b * d];
    let [dy, dx] = numbers(&first, "PixelSpacing")?;
    let mut slices = Vec::new();
    for path in paths {
        let mut ds = dicom_object::open_file(path)?;
        prepare(&mut ds)?;
        for key in [
            "StudyInstanceUID",
            "SeriesInstanceUID",
            "PatientID",
            "FrameOfReferenceUID",
            "Rows",
            "Columns",
            "PixelSpacing",
            "ImageOrientationPatient",
        ] {
            ensure!(
                text(&ds, key).ok() == text(&first, key).ok(),
                "mixed series: {key}"
            );
        }
        let p = numbers::<3>(&ds, "ImagePositionPatient")?;
        let data = ds.decode_pixel_data()?;
        ensure!(
            data.samples_per_pixel() == 1 && data.number_of_frames() == 1,
            "expected monochrome slice"
        );
        slices.push((
            p.iter().zip(n).map(|(x, y)| x * y).sum::<f64>(),
            p,
            data.to_vec::<f32>()?,
        ));
    }
    slices.sort_by(|a, b| a.0.total_cmp(&b.0));
    let origin = slices[0].1;
    let step = slices[1].0 - slices[0].0;
    ensure!(step > 0.001 && dx > 0. && dy > 0., "invalid spacing");
    let normal_dir = std::array::from_fn(|i| (slices[1].1[i] - origin[i]) / step);
    let geometry = io::VolumeGeometry {
        row_dir: [a, b, c],
        col_dir: [d, e, f],
        normal_dir,
        col_spacing_mm: dx,
        row_spacing_mm: dy,
        step_mm: step,
        origin,
    };
    let mut samples = Vec::new();
    for (i, (_, p, values)) in slices.into_iter().enumerate() {
        ensure!(
            (0..3).all(|k| (p[k] - origin[k] - i as f64 * step * normal_dir[k]).abs() <= 0.01),
            "irregular stack"
        );
        samples.extend(values);
    }
    io::write_nifti(
        &samples,
        (
            text(&first, "Columns")?.parse()?,
            text(&first, "Rows")?.parse()?,
            paths.len() as u32,
        ),
        &geometry,
        out,
        true,
    )?;
    Ok(())
}

fn waveform(ds: &File, out: &Path) -> Result<()> {
    let mut csv = csv::Writer::from_path(out)?;
    csv.write_record(["group", "seconds", "channel", "value"])?;
    for (i, group) in ds
        .element_by_name("WaveformSequence")?
        .items()
        .context("missing sequence")?
        .iter()
        .enumerate()
    {
        let hz: f64 = text(group, "SamplingFrequency")?.parse()?;
        let channels = group
            .element_by_name("ChannelDefinitionSequence")?
            .items()
            .context("missing channels")?;
        let kind = text(group, "WaveformSampleInterpretation")?;
        let bytes = group.element_by_name("WaveformData")?.to_bytes()?;
        let width = match kind.as_str() {
            "SB" | "UB" => 1,
            "SS" | "US" => 2,
            _ => bail!("unsupported waveform encoding"),
        };
        ensure!(hz > 0. && !channels.is_empty(), "invalid waveform");
        let samples: usize = text(group, "NumberOfWaveformSamples")?.parse()?;
        ensure!(
            samples <= bytes.len() / width / channels.len(),
            "truncated samples"
        );
        for (j, s) in bytes
            .chunks_exact(width)
            .take(samples * channels.len())
            .enumerate()
        {
            let k = j % channels.len();
            let value = match kind.as_str() {
                "SB" => s[0] as i8 as f64,
                "UB" => s[0] as f64,
                "SS" => i16::from_le_bytes([s[0], s[1]]) as f64,
                _ => u16::from_le_bytes([s[0], s[1]]) as f64,
            };
            let param = |key, default| {
                text(&channels[k], key)
                    .ok()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(default)
            };
            let scaled = value
                * param("ChannelSensitivity", 1.)
                * param("ChannelSensitivityCorrectionFactor", 1.)
                + param("ChannelBaseline", 0.);
            csv.serialize((i, (j / channels.len()) as f64 / hz, k, scaled))?;
        }
    }
    csv.flush()?;
    Ok(())
}

pub fn convert(ds: &File, plan: &Plan, out: &Path) -> Result<()> {
    match plan.format.as_str() {
        "pdf" | "stl" => {
            let mime = text(ds, "MIMETypeOfEncapsulatedDocument")?.to_ascii_lowercase();
            ensure!(
                if plan.format == "pdf" {
                    mime == "application/pdf"
                } else {
                    matches!(
                        mime.as_str(),
                        "model/stl" | "application/sla" | "application/vnd.ms-pki.stl"
                    )
                },
                "wrong MIME type"
            );
            let data = ds.element_by_name("EncapsulatedDocument")?.to_bytes()?;
            let n = ds
                .element_by_name("EncapsulatedDocumentLength")
                .ok()
                .map(|e| e.to_int::<usize>())
                .transpose()?
                .unwrap_or(data.len());
            fs::write(out, data.get(..n).context("document length")?)?;
            return Ok(());
        }
        "csv" => return waveform(ds, out),
        "json" => {
            let mut selection = Object::new_empty();
            for key in [
                "ContentSequence",
                "ReferencedSeriesSequence",
                "StructureSetROISequence",
                "ROIContourSequence",
                "SegmentSequence",
                "GraphicAnnotationSequence",
                "DisplayedAreaSelectionSequence",
                "ConceptNameCodeSequence",
            ] {
                if let Ok(e) = ds.element_by_name(key) {
                    selection.put(e.clone());
                }
            }
            ensure!(selection.iter().next().is_some(), "missing structured data");
            fs::write(out, dicom_json::to_vec(&selection)?)?;
            return Ok(());
        }
        _ => {}
    }
    let data = ds.decode_pixel_data()?;
    let (w, h, d, c) = (
        data.columns(),
        data.rows(),
        data.number_of_frames(),
        data.samples_per_pixel(),
    );
    ensure!(
        matches!(c, 1 | 3) && w > 0 && h > 0 && d > 0,
        "unsupported pixel grid"
    );
    if plan.format == "npy" {
        let mut dims = vec![h, w];
        if d > 1 {
            dims.insert(0, d);
        }
        if c > 1 {
            dims.push(c as u32);
        }
        let sign = if text(ds, "PixelRepresentation")? == "1" {
            "i"
        } else {
            "u"
        };
        let bytes = data.bits_allocated().div_ceil(8);
        ensure!(matches!(bytes, 1 | 2), "unsupported dtype");
        let mut header = format!(
            "{{'descr': '<{sign}{bytes}', 'fortran_order': False, 'shape': ({})}}",
            dims.iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
        header.push_str(&" ".repeat((64 - (11 + header.len()) % 64) % 64));
        header.push('\n');
        let mut file = std::io::BufWriter::new(fs::File::create(out)?);
        file.write_all(b"\x93NUMPY\x01\x00")?;
        file.write_all(&(header.len() as u16).to_le_bytes())?;
        file.write_all(header.as_bytes())?;
        for v in data.to_vec_with_options::<i32>(&raw())? {
            file.write_all(&v.to_le_bytes()[..bytes as usize])?;
        }
        file.flush()?;
        return Ok(());
    }
    let fps = plan
        .fps
        .or_else(|| text(ds, "CineRate").ok()?.parse().ok())
        .unwrap_or(10.);
    ensure!(fps.is_finite() && fps > 0., "invalid frame rate");
    let [x, y, cw, ch] = region(plan, w, h)?;
    let [rw, rh] = plan.resize.unwrap_or([cw, ch]);
    let angle = plan.rotate.unwrap_or(0).rem_euclid(360);
    let (ow, oh) = if angle % 180 == 0 { (rw, rh) } else { (rh, rw) };
    let mut movie = if plan.format == "mp4" {
        Some(io::movie_writer(ow, oh, fps, io::MovieFormat::Mp4)?)
    } else {
        None
    };
    let mut gif = if plan.format == "gif" {
        Some(image::codecs::gif::GifEncoder::new(fs::File::create(out)?))
    } else {
        None
    };
    let mut tiff = if plan.format == "tiff" {
        Some(tiff::encoder::TiffEncoder::new(fs::File::create(out)?)?)
    } else {
        None
    };
    let values = data.to_vec::<f64>()?;
    let [lo, hi] = plan.window.unwrap_or_else(|| {
        values
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], &x| {
                [l.min(x), h.max(x)]
            })
    });
    let inverse = text(ds, "PhotometricInterpretation")? == "MONOCHROME1";
    for samples in values.chunks_exact(w as usize * h as usize * c as usize) {
        let img = if c == 1 {
            let pixels = samples
                .iter()
                .map(|x| {
                    let v = ((x - lo) * 255. / (hi - lo).max(1e-8)) as u8;
                    if inverse {
                        255 - v
                    } else {
                        v
                    }
                })
                .collect();
            DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, pixels).context("plane")?)
        } else {
            DynamicImage::ImageRgb8(
                RgbImage::from_raw(w, h, samples.iter().map(|&x| x as u8).collect())
                    .context("RGB")?,
            )
        };
        let img = img
            .crop_imm(x, y, cw, ch)
            .resize_exact(rw, rh, imageops::FilterType::Triangle);
        let img = match angle {
            90 => img.rotate270(),
            180 => img.rotate180(),
            270 => img.rotate90(),
            _ => img,
        };
        if let Some(movie) = movie.as_mut() {
            movie.add_rgb(img.to_rgb8().as_raw())?;
        } else if let Some(gif) = gif.as_mut() {
            gif.encode_frame(image::Frame::from_parts(
                img.to_rgba8(),
                0,
                0,
                image::Delay::from_numer_denom_ms((1000. / fps).round() as u32, 1),
            ))?;
        } else if let Some(tiff) = tiff.as_mut() {
            if c == 1 {
                tiff.write_image::<tiff::encoder::colortype::Gray8>(
                    ow,
                    oh,
                    img.to_luma8().as_raw(),
                )?
            } else {
                tiff.write_image::<tiff::encoder::colortype::RGB8>(ow, oh, img.to_rgb8().as_raw())?
            }
        } else {
            ensure!(d == 1, "use TIFF/GIF/MP4 for multiple frames");
            img.save(out)?;
        }
    }
    if let Some(movie) = movie {
        fs::write(out, io::finish_movie(movie)?)?;
    }
    Ok(())
}

use super::*;
use crate::archive::{ENTRIES, FILE};
use dicom_pixeldata::{
    PhotometricInterpretation as Photo, PixelDecoder, PixelRepresentation, PlanarConfiguration,
};
use sha2::{Digest, Sha256};

const VOXELS: usize = 128 << 20;

impl Imaging {
    pub(super) fn add(
        &mut self,
        data: &[u8],
        expected: Option<&[String; 3]>,
    ) -> Result<(), String> {
        if data.len() > FILE {
            return Err("limit".into());
        }
        if expected.is_some() || data.get(128..132) == Some(b"DICM") {
            return self.add_file(data, expected);
        }
        // Roll back only appended data. Do not clone existing image buffers.
        let before: Vec<_> = self
            .series
            .iter()
            .map(|s| (s.slices.len(), s.window))
            .collect();
        let counts = (self.voxels, self.skipped, self.duplicates);
        let previous = self.imported.clone();
        let result = archive::visit(data, &mut |bytes| self.add_file(bytes, None));
        if result.is_err() {
            self.series.truncate(before.len());
            for (s, (len, window)) in self.series.iter_mut().zip(before) {
                s.slices.truncate(len);
                s.window = window;
            }
            (self.voxels, self.skipped, self.duplicates) = counts;
            self.imported = previous;
        }
        result
    }

    fn add_file(&mut self, data: &[u8], expected: Option<&[String; 3]>) -> Result<(), String> {
        // Only suppress identical original bytes. A reused SOP UID can refer to changed pixels.
        let digest: Option<[u8; 32]> = expected.is_none().then(|| Sha256::digest(data).into());
        if digest
            .as_ref()
            .is_some_and(|key| self.imported.contains(key))
        {
            self.duplicates = self.duplicates.saturating_add(1);
            return Ok(());
        }
        let used = self.skipped
            + self
                .series
                .iter()
                .map(|s| s.slices.len().max(1))
                .sum::<usize>();
        if used >= ENTRIES {
            return Err("limit".into());
        }
        let mut s = match decode(data, VOXELS - self.voxels, expected) {
            Ok(s) => s,
            Err("limit") => return Err("limit".into()),
            Err(_) if expected.is_some() => return Err("identity".into()),
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        };
        if s.slices.len().max(1) > ENTRIES - used {
            return Err("limit".into());
        }
        let added = s
            .study
            .video
            .as_ref()
            .map_or_else(|| s.dims.iter().product::<usize>(), Vec::len);
        if added > VOXELS - self.voxels {
            return Err("limit".into());
        }
        // Never group absent UIDs, different frames of reference, localizers, or multiframe cine.
        let matching = self.series.iter_mut().find(|v| {
            !s.key.is_empty()
                && s.key == v.key
                && !s.multi
                && !v.multi
                && s.kind == v.kind
                && s.inverse == v.inverse
                && s.dims[..2] == v.dims[..2]
                && s.spacing[..2] == v.spacing[..2]
                && s.study.voi_lut == v.study.voi_lut
                && s.tags.get("VOILUTFunction") == v.tags.get("VOILUTFunction")
                && s.calibrated == v.calibrated
                && s.study.video.is_none()
                && v.study.video.is_none()
                && s.slices
                    .first()
                    .zip(v.slices.first())
                    .is_some_and(|(a, b)| a.rgb.is_some() == b.rgb.is_some())
                && s.axes
                    .iter()
                    .flatten()
                    .zip(v.axes.iter().flatten())
                    .all(|(a, b)| (a - b).abs() < 0.0001)
        });
        if let Some(v) = matching {
            if !v.tags.contains_key("WindowCenter") && !v.tags.contains_key("WindowWidth") {
                // A uniform first slice should not determine contrast for the whole study.
                let low = (v.window[0] - v.window[1] / 2.).min(s.window[0] - s.window[1] / 2.);
                let high = (v.window[0] + v.window[1] / 2.).max(s.window[0] + s.window[1] / 2.);
                v.window = [(low + high) / 2., (high - low).max(1.)];
            }
            v.slices.append(&mut s.slices)
        } else if self.series.len() < 256 {
            self.series.push(s)
        } else {
            return Err("limit".into());
        }
        if let Some(key) = digest {
            self.imported.insert(key);
        }
        self.voxels += added;
        Ok(())
    }
}

fn decode(
    data: &[u8],
    budget: usize,
    expected: Option<&[String; 3]>,
) -> Result<Series, &'static str> {
    let mut obj = metadata::open(data, false)?;
    let transfer_syntax = obj.meta().transfer_syntax().to_string();
    let d = metadata::frame_count(&obj)?;
    compressed::normalize(&mut obj, budget)?;
    compressed::expand_422(&mut obj, budget)?;
    let text = |tag: &str| {
        obj.element_by_name(tag)
            .ok()
            .and_then(|e| e.to_str().ok())
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    if let Some(request) = expected {
        let actual = ["StudyInstanceUID", "SeriesInstanceUID", "SOPInstanceUID"].map(text);
        if &actual != request || actual.iter().any(String::is_empty) {
            return Err("identity");
        }
    }
    if matches!(
        transfer_syntax.strip_prefix("1.2.840.10008.1.2.4."),
        Some("102" | "102.1" | "103" | "103.1" | "104" | "104.1" | "107" | "108")
    ) {
        return cine::mp4(&obj, budget);
    }
    let numbers = |tag: &str| {
        obj.element_by_name(tag)
            .ok()
            .and_then(|e| e.to_multi_float32().ok())
            .filter(|v| v.iter().all(|x| x.is_finite()))
            .unwrap_or_default()
    };
    let number = |tag: &str| {
        obj.element_by_name(tag)
            .ok()
            .and_then(|e| e.to_int::<usize>().ok())
    };
    let w = number("Columns").ok_or("dimensions")?;
    let h = number("Rows").ok_or("dimensions")?;
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || !(1..=ENTRIES).contains(&d)
        || w * h > budget / d
        || w * h > (32 << 20) / d
    {
        return Err("limit");
    }
    use dicom_core::Tag;
    enum FloatPixels<'a> {
        Single(&'a [f32]),
        Double(&'a [f64]),
    }
    let floats = match (
        obj.get(Tag(0x7fe0, 8)),
        obj.get(Tag(0x7fe0, 9)),
        obj.get(Tag(0x7fe0, 16)),
    ) {
        (Some(el), None, None) if number("BitsAllocated") == Some(32) => Some(FloatPixels::Single(
            el.float32_slice().map_err(|_| "float")?,
        )),
        (None, Some(el), None) if number("BitsAllocated") == Some(64) => Some(FloatPixels::Double(
            el.float64_slice().map_err(|_| "float")?,
        )),
        (None, None, _) => None,
        _ => return Err("pixels"),
    };
    let decoded = if let Some(values) = &floats {
        let len = match values {
            FloatPixels::Single(v) => v.len(),
            FloatPixels::Double(v) => v.len(),
        };
        if len != w * h * d
            || number("SamplesPerPixel") != Some(1)
            || text("PhotometricInterpretation") != "MONOCHROME2"
            || [
                "ModalityLUTSequence",
                "FloatPixelPaddingValue",
                "DoubleFloatPixelPaddingValue",
            ]
            .iter()
            .any(|n| obj.element_by_name(n).is_ok())
        {
            return Err("float");
        }
        None
    } else {
        if !matches!(number("SamplesPerPixel"), Some(1 | 3))
            || !matches!(number("BitsAllocated"), Some(8 | 16))
        {
            return Err("format");
        }
        let data = obj.decode_pixel_data().map_err(|_| "codec")?;
        if data.rows() as usize != h
            || data.columns() as usize != w
            || data.number_of_frames() as usize != d
        {
            return Err("dimensions");
        }
        Some(data)
    };
    let (bits, allocated, signed, photo, color) = if let Some(data) = &decoded {
        let bits = data.bits_stored();
        let allocated = data.bits_allocated();
        if bits == 0 || bits > allocated || allocated > 16 || data.high_bit() != bits - 1 {
            return Err("bits");
        }
        let photo = data.photometric_interpretation();
        let color = match (photo, data.samples_per_pixel()) {
            (Photo::Monochrome1 | Photo::Monochrome2, 1) => false,
            (Photo::Rgb | Photo::YbrFull, 3) if allocated == 8 => true,
            _ => return Err("color"),
        };
        (
            bits,
            allocated,
            data.pixel_representation() == PixelRepresentation::Signed,
            photo,
            color,
        )
    } else {
        (0, 0, false, &Photo::Monochrome2, false)
    };
    let modality_lut = lut::Lut::read(&obj, "ModalityLUTSequence")?;
    let voi_lut = lut::Lut::read(&obj, "VOILUTSequence")?;
    if modality_lut.is_some()
        && (!text("RescaleSlope").is_empty() || !text("RescaleIntercept").is_empty())
    {
        return Err("lut");
    }
    let rescale = decoded
        .as_ref()
        .map(|data| data.rescale())
        .transpose()
        .map_err(|_| "rescale")?;
    let float_scale = |name, default| -> Result<f32, &'static str> {
        if floats.is_none() || text(name).is_empty() {
            Ok(default)
        } else {
            text(name).parse().map_err(|_| "rescale")
        }
    };
    let slope = float_scale("RescaleSlope", 1.)?;
    let intercept = float_scale("RescaleIntercept", 0.)?;
    let kind = text("Modality");
    let enhanced = if matches!(kind.as_str(), "CT" | "MR" | "PT") && d > 1 {
        study::enhanced(&obj, d)
    } else {
        None
    };
    let mut spacing = enhanced
        .as_ref()
        .map(|e| e.spacing.clone())
        .unwrap_or_else(|| numbers("PixelSpacing"));
    if spacing.is_empty() && kind == "US" {
        spacing = study::ultrasound_spacing(&obj, w, h).unwrap_or_default()
    }
    let projection = matches!(kind.as_str(), "DX" | "CR" | "MG" | "RF" | "XA" | "IO");
    let valid = |sp: &[f32]| sp.len() == 2 && sp.iter().all(|v| *v > 0.0001 && *v < 1000.);
    let mut detector = numbers("ImagerPixelSpacing");
    if !valid(&detector) {
        detector = numbers("NominalScannedPixelSpacing");
    }
    let calibrated = valid(&spacing)
        && (!projection
            || matches!(
                text("PixelSpacingCalibrationType").as_str(),
                "GEOMETRY" | "FIDUCIAL"
            )
            || (valid(&detector) && spacing != detector));
    let spacing = if valid(&spacing) || (projection && valid(&detector)) {
        if !valid(&spacing) {
            spacing = detector
        }
        [spacing[1], spacing[0], 1.]
    } else {
        [1.; 3]
    };
    let mut axes = [[0.; 3]; 3];
    if let [a, b, c, d, e, f] = enhanced
        .as_ref()
        .map(|e| e.orientation.clone())
        .unwrap_or_else(|| numbers("ImageOrientationPatient"))[..]
    {
        let (x, y) = ([a, b, c], [d, e, f]);
        if (dot(x, x) - 1.).abs() < 0.001
            && (dot(y, y) - 1.).abs() < 0.001
            && dot(x, y).abs() < 0.001
        {
            axes = [x, y, cross(x, y)]
        }
    }
    let origin: Option<V3> = numbers("ImagePositionPatient").try_into().ok();
    let instance = text("InstanceNumber").parse().unwrap_or(0);
    let mut slices = Vec::with_capacity(d);
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    // Padding is defined on stored samples. A modality LUT can map valid
    // intensities and padding to the same output, so retain the source mask.
    let padding = if projection && !color {
        numbers("PixelPaddingValue").first().map(|&a| {
            let b = numbers("PixelPaddingRangeLimit")
                .first()
                .copied()
                .unwrap_or(a);
            a.min(b)..=a.max(b)
        })
    } else {
        None
    };
    for frame in 0..d {
        if let Some(values) = &floats {
            let mut pixels = Vec::with_capacity(w * h);
            for i in frame * w * h..(frame + 1) * w * h {
                let value = match values {
                    FloatPixels::Single(v) => v[i],
                    FloatPixels::Double(v) => v[i] as f32,
                };
                let v = value * slope + intercept;
                if !v.is_finite() {
                    return Err("float");
                }
                low = low.min(v);
                high = high.max(v);
                pixels.push(v);
            }
            slices.push(Slice {
                padding: None,
                instance: if d > 1 { frame as i32 } else { instance },
                sop: text("SOPInstanceUID"),
                origin: enhanced.as_ref().map(|e| e.origins[frame]).or(origin),
                pixels,
                rgb: None,
            });
            continue;
        }
        let decoded = decoded.as_ref().ok_or("pixels")?;
        let raw = decoded.frame_data(frame as u32).map_err(|_| "pixels")?;
        if raw.len() != w * h * (allocated / 8) as usize * decoded.samples_per_pixel() as usize {
            return Err("pixels");
        }
        let mut pixels = Vec::with_capacity(w * h);
        let mut pad_mask = padding.as_ref().map(|_| Vec::with_capacity(w * h));
        let mut rgb = None;
        if color {
            let mut colors = Vec::with_capacity(w * h * 3);
            for i in 0..w * h {
                let [a, b, c]: V3 = std::array::from_fn(|j| {
                    raw[if decoded.planar_configuration() == PlanarConfiguration::Standard {
                        3 * i + j
                    } else {
                        j * w * h + i
                    }] as f32
                });
                let [r, g, b] = if photo == &Photo::Rgb {
                    [a, b, c]
                } else {
                    let (cb, cr) = (b - 128., c - 128.);
                    [
                        a + 1.402 * cr,
                        a - 0.344136 * cb - 0.714136 * cr,
                        a + 1.772 * cb,
                    ]
                };
                colors.extend([r, g, b].map(|v| v.round() as u8));
                pixels.push(0.299 * r + 0.587 * g + 0.114 * b);
            }
            rgb = Some(colors);
            low = 0.;
            high = 255.;
        } else {
            let rescale = rescale.as_ref().ok_or("rescale")?;
            let scale = rescale.get(frame).or(rescale.first()).ok_or("rescale")?;
            let range = 1i32 << bits;
            for chunk in raw.chunks_exact((allocated / 8) as usize) {
                let value = if allocated == 8 {
                    chunk[0] as i32
                } else {
                    u16::from_ne_bytes([chunk[0], chunk[1]]) as i32
                };
                let value = value & (range - 1);
                let value = if signed && value >= range / 2 {
                    value - range
                } else {
                    value
                };
                let v = modality_lut.as_ref().map_or_else(
                    || (value as f64 * scale.slope + scale.intercept) as f32,
                    |lut| lut.map(value as f32),
                );
                if !v.is_finite() {
                    return Err("rescale");
                }
                let pad = padding
                    .as_ref()
                    .is_some_and(|r| r.contains(&(value as f32)));
                if let Some(mask) = &mut pad_mask {
                    mask.push(pad);
                }
                if !pad {
                    low = low.min(v);
                    high = high.max(v);
                }
                pixels.push(v);
            }
        }
        slices.push(Slice {
            padding: pad_mask,
            instance: if d > 1 { frame as i32 } else { instance },
            sop: text("SOPInstanceUID"),
            origin: enhanced.as_ref().map(|e| e.origins[frame]).or(origin),
            pixels,
            rgb,
        });
    }
    if low > high {
        return Err("window");
    }
    let function = text("VOILUTFunction");
    if !matches!(
        function.as_str(),
        "" | "LINEAR" | "LINEAR_EXACT" | "SIGMOID"
    ) && voi_lut.is_none()
    {
        return Err("lut");
    }
    let continuous = matches!(function.as_str(), "LINEAR_EXACT" | "SIGMOID")
        || (function.is_empty() && kind == "PT");
    let windows: Vec<_> = numbers("WindowCenter")
        .into_iter()
        .zip(numbers("WindowWidth"))
        .filter(|(_, w)| *w > 0. && (continuous || *w >= 1.))
        .take(32)
        .map(|(c, w)| [c, w])
        .collect();
    let window = windows.first().copied().unwrap_or([
        low * 0.5 + high * 0.5,
        (high - low).max(if continuous { 0.001 } else { 1. }),
    ]);
    if !window[1].is_finite() {
        return Err("window");
    }
    let mut tags = BTreeMap::new();
    for tag in [
        "Modality",
        "ImageLaterality",
        "Laterality",
        "ViewPosition",
        "ImagerPixelSpacing",
        "NominalScannedPixelSpacing",
        "PixelSpacingCalibrationType",
        "PresentationIntentType",
        "PresentationLUTShape",
        "VOILUTFunction",
        "PhotometricInterpretation",
        "AngioFlag",
        "AcquisitionContrast",
        "ComplexImageComponent",
        "Units",
        "SUVType",
        "DecayCorrection",
        "CorrectedImage",
        "CountsSource",
        "NumberOfTimeSlices",
        "NumberOfTimeSlots",
        "FrameTime",
        "RecommendedDisplayFrameRate",
        "StartTrim",
        "StopTrim",
        "CineRate",
        "EchoNumbers",
        "FlipAngle",
        "ImagingFrequency",
        "TemporalPositionIdentifier",
        "Rows",
        "Columns",
        "NumberOfFrames",
        "SeriesNumber",
        "PixelSpacing",
        "ImageOrientationPatient",
        "SliceThickness",
        "BitsStored",
        "BitsAllocated",
        "PixelRepresentation",
        "PhotometricInterpretation",
        "RescaleSlope",
        "RescaleIntercept",
        "RescaleType",
        "WindowCenter",
        "WindowWidth",
        "KVP",
        "EchoTime",
        "RepetitionTime",
        "MagneticFieldStrength",
    ] {
        let v = text(tag);
        if !v.is_empty() {
            tags.insert(tag.into(), v.chars().take(180).collect());
        }
    }
    tags.insert("TransferSyntaxUID".into(), transfer_syntax);
    let study = text("StudyInstanceUID");
    let series = text("SeriesInstanceUID");
    let patient = text("PatientID");
    let issuer = text("IssuerOfPatientID");
    let frame = text("FrameOfReferenceUID");
    let space = (!study.is_empty() && !frame.is_empty() && !series.is_empty())
        .then(|| (study.clone(), frame));
    let mut key = if study.is_empty() || series.is_empty() {
        String::new()
    } else {
        json!([
            study,
            series,
            text("FrameOfReferenceUID"),
            patient,
            issuer,
            text("EchoNumbers"),
            text("TemporalPositionIdentifier"),
            text("EchoTime")
        ])
        .to_string()
    };
    if !key.is_empty() && (projection || matches!(kind.as_str(), "MR" | "PT")) {
        let group = if projection {
            vec![
                text("ImageLaterality"),
                text("Laterality"),
                text("ViewPosition"),
            ]
        } else {
            vec![
                text("ComplexImageComponent"),
                text("ImageType"),
                text("Units"),
                text("SUVType"),
                text("DecayCorrection"),
                text("AcquisitionContrast"),
                text("TriggerTime"),
                text("FrameReferenceTime"),
            ]
        };
        if group.iter().any(|v| !v.is_empty()) {
            key.push_str(&json!(group).to_string());
        }
    }
    let date = study::date(&text("StudyDate"));
    let scout = matches!(kind.as_str(), "CT" | "MR")
        && text("ImageType")
            .split('\\')
            .any(|s| matches!(s, "SCOUT" | "LOCALIZER"));
    if scout && !key.is_empty() {
        key.push_str("scout");
    }
    let times = cine::frame_times(numbers("FrameTimeVector"), d);
    let fps = numbers("FrameTime")
        .first()
        .filter(|v| **v > 0.)
        .map(|v| 1000. / v)
        .or_else(|| numbers("RecommendedDisplayFrameRate").first().copied())
        .or_else(|| numbers("CineRate").first().copied())
        .filter(|v| v.is_finite() && *v >= 1. && *v <= 240.);
    let trim = match (number("StartTrim"), number("StopTrim")) {
        (Some(first), Some(last)) if first > 0 && first <= last && last <= d => {
            Some([first - 1, last - 1])
        }
        _ => None,
    };
    let mut label = format!("{} · Series {}", kind, text("SeriesNumber"));
    if scout {
        label.push_str(" · Localizer");
    }
    if kind == "ES" {
        label = format!("내시경 · ES {}", text("SeriesNumber"));
    }
    if kind == "MR" && !text("EchoTime").is_empty() {
        label.push_str(&format!(" · TE {}", text("EchoTime")))
    }
    if projection {
        for tag in [
            "ViewPosition",
            if text("ImageLaterality").is_empty() {
                "Laterality"
            } else {
                "ImageLaterality"
            },
        ] {
            if let Some(v) = tags.get(tag) {
                label.push_str(&format!(" · {v}"))
            }
        }
    }
    if kind == "MR" && !text("ComplexImageComponent").is_empty() {
        label.push_str(&format!(" · {}", text("ComplexImageComponent")));
    }
    if kind == "MR" && text("AngioFlag") == "Y" {
        label.push_str(" · MRA");
    }
    Ok(Series {
        study: study::Study {
            subject: (!patient.is_empty()).then_some((patient, issuer)),
            date,
            fps,
            voi_lut,
            space,
            windows,
            spatial_frames: enhanced.is_some(),
            times,
            trim,
            scout,
            video: None,
        },
        key,
        label,
        kind,
        window,
        spacing,
        axes,
        stack: false,
        slices,
        calibrated,
        tags,
        inverse: photo == &Photo::Monochrome1,
        multi: d > 1,
        dims: [w, h, d],
    })
}

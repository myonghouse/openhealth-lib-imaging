use dicom_core::{
    dictionary::{DataDictionary, DataDictionaryEntry},
    header::Header,
    Tag, VR,
};
use dicom_object::InMemDicomObject;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct Edit {
    #[serde(default)]
    pub parents: Vec<([u16; 2], usize)>,
    pub tag: [u16; 2],
    pub value: String,
}

fn editable(tag: Tag, vr: VR) -> bool {
    tag.0 >= 8
        && matches!(
            vr,
            VR::PN | VR::LO | VR::SH | VR::AE | VR::CS | VR::ST | VR::LT | VR::UT | VR::UC
        )
}

fn apply(
    object: &mut InMemDicomObject,
    edit: &Edit,
    path: &[([u16; 2], usize)],
) -> Result<(), String> {
    if let Some((([group, element], index), rest)) = path.split_first() {
        let mut result = Err("path".into());
        object.update_value(Tag(*group, *element), |value| {
            if let Some(item) = value.items_mut().and_then(|items| items.get_mut(*index)) {
                result = apply(item, edit, rest);
            }
        });
        return result;
    }
    let tag = Tag(edit.tag[0], edit.tag[1]);
    let vr = object.element(tag).map_err(|_| "tag")?.vr();
    let valid = edit
        .value
        .bytes()
        .all(|b| (32..=126).contains(&b) && b != 92)
        && match vr {
            VR::PN => {
                edit.value.split('=').count() <= 3
                    && edit
                        .value
                        .split('=')
                        .all(|v| v.len() <= 64 && v.split('^').count() <= 5)
            }
            VR::SH | VR::AE => edit.value.len() <= 16,
            VR::CS => {
                edit.value.len() <= 16
                    && edit.value.bytes().all(|b| {
                        b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b' ' | b'_')
                    })
            }
            VR::LO => edit.value.len() <= 64,
            VR::ST => edit.value.len() <= 1024,
            VR::LT => edit.value.len() <= 10240,
            _ => true,
        };
    if !editable(tag, vr) || !valid {
        return Err("value".into());
    }
    object.put_str(tag, vr, edit.value.clone());
    Ok(())
}

fn rows(object: &InMemDicomObject, depth: usize, remaining: &mut usize) -> Vec<Value> {
    let mut result = Vec::new();
    for element in object.iter() {
        if *remaining == 0 {
            break;
        }
        *remaining -= 1;
        let tag = element.tag();
        let vr = element.vr();
        let value = match vr {
            VR::SQ | VR::OB | VR::OW | VR::OF | VR::OD | VR::OL | VR::OV | VR::UN => None,
            _ => element
                .to_str()
                .ok()
                .map(|s| s.chars().take(512).collect::<String>()),
        };
        let children = if depth < 12 {
            element.items().map(|items| {
                let mut children = Vec::new();
                for item in items {
                    if *remaining == 0 {
                        break;
                    }
                    children.push(rows(item, depth + 1, remaining));
                }
                children
            })
        } else {
            None
        };
        let keyword = dicom_object::StandardDataDictionary
            .by_tag(tag)
            .map(|entry| entry.alias().to_owned());
        result.push(json!({
            "keyword":keyword,
            "tag": [tag.0, tag.1], "vr": vr.to_string(), "value": value,
            "editable": editable(tag,vr), "items": children
        }));
    }
    result
}

pub(super) fn execute(bytes: &[u8], edits: Option<&[Edit]>) -> Result<Vec<u8>, String> {
    let mut object = open(bytes, false)?;
    let Some(edits) = edits else {
        return serde_json::to_vec(&rows(&object, 0, &mut 20_000)).map_err(|_| "metadata".into());
    };
    for edit in edits {
        if edit.parents.len() > 12 {
            return Err("path".into());
        }
        apply(&mut object, edit, &edit.parents)?;
    }
    let mut output = Vec::new();
    object.write_all(&mut output).map_err(|_| "write")?;
    Ok(output)
}

// Some exporters use vendor labels in the leading Specific Character Set.
// Only splice a verified element boundary, never search patient or pixel bytes.
fn charset_alias(bytes: &[u8]) -> Option<(usize, usize, &'static [u8])> {
    let base = if bytes.get(128..132) == Some(b"DICM") {
        132
    } else if bytes.starts_with(b"DICM") {
        4
    } else {
        return None;
    };
    let meta = bytes.get(base..)?;
    if !meta.starts_with(b"\x02\0\0\0UL\x04\0") {
        return None;
    }
    let start =
        (base + 12).checked_add(u32::from_le_bytes(meta.get(8..12)?.try_into().ok()?) as usize)?;
    let tag = bytes.get(start..)?;
    if !tag.starts_with(b"\x08\0\x05\0") {
        return None;
    }
    let explicit = tag.get(4..6)? == b"CS";
    let len = if explicit {
        u16::from_le_bytes(tag.get(6..8)?.try_into().ok()?) as usize
    } else {
        u32::from_le_bytes(tag.get(4..8)?.try_into().ok()?) as usize
    };
    if len > 32 {
        return None;
    }
    let label = std::str::from_utf8(tag.get(8..8 + len)?)
        .ok()?
        .trim()
        .to_ascii_uppercase();
    let replacement: &[u8] = match label.as_str() {
        "CP949" | "EUC-KR" | "EUC_KR" | "WINDOWS-949" => b"\x0a\0ISO_IR 149",
        "SHIFT_JIS" | "SHIFT JIS" | "SHIFT-JIS" | "SJIS" | "CP932" => b"\x0a\0ISO_IR 13 ",
        "LATIN1" | "LATIN 1" | "ISO-8859-1" => b"\x0a\0ISO_IR 100",
        _ => return None,
    };
    Some((
        start + if explicit { 6 } else { 4 },
        start + 8 + len,
        replacement,
    ))
}

pub(super) fn open(
    bytes: &[u8],
    header: bool,
) -> Result<dicom_object::DefaultDicomObject, &'static str> {
    use std::io::Read;
    // A network dataset has no Part 10 meta information. Only infer native
    // encodings for group 0008 with both SOP identifiers; never guess a codec.
    if bytes.len() >= 8
        && bytes.get(128..132) != Some(b"DICM")
        && matches!(&bytes[..2], [8, 0] | [0, 8])
    {
        use dicom_transfer_syntax_registry::entries::*;
        let explicit = bytes[4..6].iter().all(u8::is_ascii_uppercase);
        let ts = match (bytes[0], explicit) {
            (8, true) => EXPLICIT_VR_LITTLE_ENDIAN.erased(),
            (8, false) => IMPLICIT_VR_LITTLE_ENDIAN.erased(),
            (0, true) => EXPLICIT_VR_BIG_ENDIAN.erased(),
            _ => return Err("dicom"),
        };
        let object = InMemDicomObject::read_dataset_with_ts(bytes, &ts).map_err(|_| "dicom")?;
        return object
            .with_meta(dicom_object::meta::FileMetaTableBuilder::new().transfer_syntax(ts.uid()))
            .map_err(|_| "dicom");
    }
    let mut options = dicom_object::OpenFileOptions::new();
    if header {
        options = options.read_until(Tag(0x7fe0, 0x0008));
    }
    if let Some((pos, end, replacement)) = charset_alias(bytes) {
        let padding: &[u8] = if bytes[pos - 2..pos] == *b"CS" {
            &[]
        } else {
            &[0, 0]
        };
        options.from_reader(
            bytes[..pos]
                .chain(&replacement[..2])
                .chain(padding)
                .chain(&replacement[2..])
                .chain(&bytes[end..]),
        )
    } else {
        options.from_reader(bytes)
    }
    .map_err(|_| "dicom")
}

pub(super) fn header(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let object = open(bytes, true)?;
    if object.iter().next().is_none() {
        return Err("dicom".into());
    }
    serde_json::to_vec(&rows(&object, 0, &mut 20_000)).map_err(|_| "metadata".into())
}

pub(super) fn directory(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let obj = open(bytes, true)?;
    let records = obj
        .element(Tag(4, 0x1220))
        .ok()
        .and_then(|e| e.items())
        .ok_or("directory")?;
    let mut paths = Vec::new();
    for item in records {
        if item
            .element(Tag(4, 0x1410))
            .ok()
            .and_then(|e| e.to_int::<u16>().ok())
            == Some(0)
        {
            continue;
        }
        let Ok(id) = item.element(Tag(4, 0x1500)) else {
            continue;
        };
        let parts = id.to_multi_str().map_err(|_| "directory")?;
        if parts.is_empty()
            || parts.len() > 8
            || parts.iter().any(|p| {
                p.is_empty() || p == "." || p == ".." || p.contains(['/', ':', '\\', '\0'])
            })
        {
            return Err("path".into());
        }
        paths.push(parts.join("/"));
    }
    serde_json::to_vec(&paths).map_err(|_| "directory".into())
}

pub(super) fn pdf(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let obj = open(bytes, false)?;
    let mime = obj
        .element(Tag(0x42, 0x12))
        .ok()
        .and_then(|e| e.to_str().ok())
        .ok_or("document")?;
    let data = obj
        .element(Tag(0x42, 0x11))
        .ok()
        .and_then(|e| e.to_bytes().ok())
        .ok_or("document")?;
    if !mime.trim().eq_ignore_ascii_case("application/pdf") || !data.starts_with(b"%PDF-") {
        return Err("document".into());
    }
    let len = obj
        .element(Tag(0x42, 0x15))
        .ok()
        .and_then(|e| e.to_int::<u32>().ok())
        .map_or(data.len(), |n| n as usize);
    if len > data.len() || data.len() - len > 1 || len < 5 {
        return Err("document".into());
    }
    Ok(data[..len].to_vec())
}

pub(super) fn frame_count(object: &InMemDicomObject) -> Result<usize, &'static str> {
    let Some(el) = object.get(Tag(0x28, 8)) else {
        return Ok(1);
    };
    let value = el.to_str().map_err(|_| "limit")?;
    if value.trim().is_empty() {
        return Ok(1);
    }
    value
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("limit")
}

// Index one local DICOM without returning names or raw identifiers to the page.
pub(super) fn folder_info(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let object = open(bytes, true)?;
    let text = |name: &str| {
        object
            .element_by_name(name)
            .ok()
            .and_then(|el| el.to_str().ok())
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    let number = |name: &str| text(name).parse::<usize>().ok();
    let w = number("Columns").ok_or("not_image")?;
    let h = number("Rows").ok_or("not_image")?;
    let d = frame_count(&object)?;
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || !(1..=4096).contains(&d)
        || w * h > (32 << 20) / d
    {
        return Err("limit".into());
    }
    let study = text("StudyInstanceUID");
    let series = text("SeriesInstanceUID");
    let key = if study.is_empty() || series.is_empty() {
        String::new()
    } else {
        format!(
            "{:x}",
            Sha256::digest(format!("{study}\0{series}").as_bytes())
        )
    };
    let modality = text("Modality");
    let modality = if !modality.is_empty()
        && modality.len() <= 16
        && modality
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        modality.as_str()
    } else {
        "Other"
    };
    Ok(json!({"key":key,"modality":modality,"dims":[w,h,d]})
        .to_string()
        .into_bytes())
}

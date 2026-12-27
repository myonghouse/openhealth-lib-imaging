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
    let mut object = dicom_object::from_reader(bytes).map_err(|_| "dicom")?;
    let Some(edits) = edits else {
        return Ok(json!(rows(&object, 0, &mut 20_000))
            .to_string()
            .into_bytes());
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

use crate::{Plan, Rule};
use anyhow::{bail, ensure, Context, Result};
use dicom_core::{
    dictionary::{DataDictionary, DataDictionaryEntry},
    header::Header,
    value::PrimitiveValue,
    DataElement, Tag, VR,
};
use dicom_object::{
    DefaultDicomObject as File, InMemDicomObject as Object, StandardDataDictionary as Dict,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub fn text(obj: &Object, name: &str) -> Result<String> {
    Ok(obj
        .element_by_name(name)?
        .to_str()?
        .trim_end_matches([' ', '\0'])
        .to_owned())
}
pub fn tag(name: &str) -> Result<Tag> {
    if let Some(entry) = Dict.by_name(name) {
        return Ok(entry.tag());
    }
    let hex = name.replace(',', "");
    ensure!(hex.len() == 8 && hex.is_ascii(), "invalid keyword or tag");
    Ok(Tag(
        u16::from_str_radix(&hex[..4], 16)?,
        u16::from_str_radix(&hex[4..], 16)?,
    ))
}
pub fn attributes(obj: &Object) -> Result<BTreeMap<String, Value>> {
    fn walk(obj: &Object, out: &mut BTreeMap<String, Value>, prefix: &str) -> Result<()> {
        for elem in obj.iter() {
            let t = elem.tag();
            let key = format!(
                "{}{}",
                prefix,
                Dict.by_tag(t)
                    .map(|e| e.alias().to_owned())
                    .unwrap_or_else(|| format!("{:04X}{:04X}", t.0, t.1))
            );
            if let Some(items) = elem.items() {
                out.insert(key.clone(), json!(items.len()));
                for (i, item) in items.iter().enumerate() {
                    walk(item, out, &format!("{key}[{i}]/"))?;
                }
            } else if matches!(
                elem.vr(),
                VR::OB | VR::OW | VR::OF | VR::OD | VR::UN | VR::OV | VR::OL
            ) {
                let mut digest = Sha256::new();
                if let Some(parts) = elem.fragments() {
                    for part in parts {
                        digest.update(part);
                    }
                } else {
                    digest.update(elem.to_bytes()?);
                }
                out.insert(key, json!(format!("{:x}", digest.finalize())));
            } else {
                out.insert(key, json!(elem.to_str()?));
            }
        }
        Ok(())
    }
    let mut result = BTreeMap::new();
    walk(obj, &mut result, "")?;
    Ok(result)
}

fn change(obj: &mut Object, path: &str, rule: &Rule) -> Result<()> {
    if let Some((step, rest)) = path.split_once('/') {
        let (name, index) = step
            .strip_suffix(']')
            .and_then(|s| s.split_once('['))
            .context("invalid sequence path")?;
        let index: usize = index.parse()?;
        let mut result = Err(anyhow::anyhow!("missing sequence or item"));
        obj.update_value(tag(name)?, |v| {
            if let Some(item) = v.items_mut().and_then(|items| items.get_mut(index)) {
                result = change(item, rest, rule);
            }
        });
        return result;
    }
    let t = tag(path)?;
    ensure!(t.0 >= 8 && t.0 != 0x7fe0 && t.1 != 0, "structural tag");
    match rule.action.as_str() {
        "delete" => ensure!(obj.remove_element(t), "missing tag"),
        "clear" => {
            let vr = obj.element(t)?.vr();
            obj.put(DataElement::new(t, vr, PrimitiveValue::Empty));
        }
        "set" => {
            let vr = obj
                .element(t)
                .ok()
                .map(|e| e.vr())
                .or_else(|| Dict.by_tag(t).map(|e| e.vr().relaxed()))
                .or_else(|| rule.vr.as_ref()?.parse().ok())
                .context("VR required")?;
            ensure!(vr != VR::SQ && !rule.value.is_null(), "supply a leaf value");
            let mut values = match &rule.value {
                Value::Array(a) => a.clone(),
                v => vec![v.clone()],
            };
            if vr == VR::PN {
                for value in &mut values {
                    *value = json!({"Alphabetic":value.as_str().context("expected name")?});
                }
            }
            if matches!(
                vr,
                VR::DS | VR::IS | VR::US | VR::SS | VR::UL | VR::SL | VR::FL | VR::FD
            ) {
                for value in &mut values {
                    if let Some(s) = value.as_str() {
                        *value = serde_json::from_str(s)?;
                    }
                }
            }
            let mut leaf: Object = dicom_json::from_value(
                json!({format!("{:04X}{:04X}",t.0,t.1):{"vr":vr.to_string(),"Value":values}}),
            )?;
            obj.put(leaf.take_element(t)?);
        }
        _ => bail!("unknown action"),
    }
    Ok(())
}

#[derive(Default)]
pub struct Cohort {
    pub subjects: BTreeMap<(String, String), String>,
    pub uids: BTreeMap<String, String>,
}
impl Cohort {
    pub fn uid(&mut self, key: String) -> String {
        self.uids
            .entry(key)
            .or_insert_with(dcmnorm::dicom_io::generate_uid)
            .clone()
    }
    fn scrub(&mut self, obj: &mut Object, anonymous: bool) {
        let tags: Vec<_> = obj.iter().map(|e| e.tag()).collect();
        for t in tags {
            let elem = obj.element(t).unwrap();
            if anonymous
                && (t.0 % 2 == 1
                    || elem.vr() == VR::PN
                    || matches!(t, Tag(0x10, 0x20 | 0x21 | 0x30)))
            {
                obj.remove_element(t);
            } else if matches!(t, Tag(0x20, 0xd | 0xe | 0x52) | Tag(8, 0x18 | 0x1155)) {
                if let Ok(value) = elem.to_str() {
                    let uid = self.uid(value.trim().to_owned());
                    obj.put_str(t, VR::UI, uid);
                }
            } else if elem.vr() == VR::SQ {
                obj.update_value(t, |value| {
                    if let Some(items) = value.items_mut() {
                        for item in items {
                            self.scrub(item, anonymous);
                        }
                    }
                });
            }
        }
    }
    pub fn process(&mut self, file: &mut File, plan: &Plan) -> Result<()> {
        for edit in &plan.edits {
            change(file, &edit.path, edit)?;
        }
        if plan.anonymize {
            let id = text(file, "PatientID")?;
            ensure!(!id.is_empty(), "missing subject ID");
            let issuer = text(file, "IssuerOfPatientID").unwrap_or_default();
            let next = format!("SUBJ{:06}", self.subjects.len() + 1);
            let subject = self.subjects.entry((issuer, id)).or_insert(next).clone();
            let mut data = Vec::new();
            file.write_all(&mut data)?;
            let clean = dicom_anonymization::Anonymizer::default().anonymize(data.as_slice())?;
            data.clear();
            clean.write(&mut data)?;
            *file = dicom_object::from_reader(data.as_slice())?;
            file.update_meta(|m| {
                m.source_application_entity_title = None;
                m.sending_application_entity_title = None;
                m.receiving_application_entity_title = None;
                m.private_information_creator_uid = None;
                m.private_information = None;
            });
            self.scrub(file, true);
            file.put_str(Tag(16, 32), VR::LO, subject);
            file.put_str(Tag(16, 16), VR::PN, "");
        } else if plan.remap_uids {
            self.scrub(file, false);
        }
        if !plan.blackout.is_empty() || (plan.format == "dcm" && plan.spatial()) {
            crate::pixels::edit(file, plan, self)?;
        }
        let sop = text(file, "SOPInstanceUID")?;
        let class = text(file, "SOPClassUID")?;
        file.update_meta(|m| {
            m.media_storage_sop_instance_uid = sop;
            m.media_storage_sop_class_uid = class;
        });
        Ok(())
    }
}

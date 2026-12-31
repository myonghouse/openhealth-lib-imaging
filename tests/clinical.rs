use openhealth_imaging::Imaging;
use serde_json::{json, Value};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

fn element((g, e): (u16, u16), vr: &str, mut data: Vec<u8>) -> Vec<u8> {
    if !data.len().is_multiple_of(2) {
        data.push(if vr == "UI" { 0 } else { b' ' })
    }
    let mut b = g.to_le_bytes().to_vec();
    b.extend(e.to_le_bytes());
    b.extend(vr.as_bytes());
    if matches!(vr, "OB" | "OW" | "OF" | "OD") {
        b.extend([0, 0]);
        b.extend((data.len() as u32).to_le_bytes());
    } else {
        b.extend((data.len() as u16).to_le_bytes())
    }
    b.extend(data);
    b
}
fn ct(z: i32, patient: &str) -> Vec<u8> {
    let mut file = vec![0; 128];
    file.extend(b"DICM");
    let tag = |g, e, vr, s: &str| element((g, e), vr, s.as_bytes().to_vec());
    let sop = "1.2.840.10008.5.1.4.1.1.2";
    let id = format!("1.2.3.4.{}", z + 1);
    let meta = [
        element((2, 1), "OB", vec![0, 1]),
        tag(2, 2, "UI", sop),
        tag(2, 3, "UI", &id),
        tag(2, 16, "UI", "1.2.840.10008.1.2.1"),
        tag(2, 18, "UI", "1.2.3.4"),
    ]
    .concat();
    file.extend(element(
        (2, 0),
        "UL",
        (meta.len() as u32).to_le_bytes().to_vec(),
    ));
    file.extend(meta);
    file.extend(
        [
            tag(8, 0x16, "UI", sop),
            tag(8, 0x18, "UI", &id),
            tag(8, 0x60, "CS", "CT"),
            tag(0x10, 0x20, "LO", patient),
            tag(0x20, 0xd, "UI", "1.2.3"),
            tag(0x20, 0xe, "UI", "1.2.3.4"),
            tag(0x20, 0x13, "IS", &(100 - z).to_string()),
            tag(0x20, 0x32, "DS", &format!("0\\0\\{z}")),
            tag(0x20, 0x37, "DS", "1\\0\\0\\0\\1\\0"),
            element((0x28, 2), "US", vec![1, 0]),
            tag(0x28, 4, "CS", "MONOCHROME2"),
            element((0x28, 0x10), "US", vec![3, 0]),
            element((0x28, 0x11), "US", vec![3, 0]),
            tag(0x28, 0x30, "DS", "2\\0.5"),
        ]
        .concat(),
    );
    for (id, v) in [(0x100, 16), (0x101, 12), (0x102, 11), (0x103, 1)] {
        file.extend(element((0x28, id), "US", vec![v, 0]));
    }
    file.extend(tag(0x28, 0x1052, "DS", "-10"));
    file.extend(tag(0x28, 0x1053, "DS", "2"));
    let mut values = [0x0fffu16; 9];
    values[4] = z as u16 * 100;
    file.extend(element(
        (0x7fe0, 16),
        "OW",
        values.into_iter().flat_map(u16::to_le_bytes).collect(),
    ));
    file
}
fn get(s: &mut Imaging, cmd: Value) -> Value {
    serde_json::from_slice(&s.execute(&cmd.to_string(), &[]).unwrap()).unwrap()
}
fn add(s: &mut Imaging, b: &[u8]) {
    s.execute(r#"{"op":"add"}"#, b).unwrap();
}
#[test]
fn archive_sort_scale_geometry_and_export() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for z in [4, 0, 2] {
        zip.start_file(format!("{z}.dcm"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&ct(z, "synthetic-id")).unwrap();
    }
    let mut s = Imaging::new();
    add(&mut s, &zip.finish().unwrap().into_inner());
    add(&mut s, b"readme");
    let cat = get(&mut s, json!({"op":"catalog"}));
    assert_eq!(cat["skipped"], 1);
    assert_eq!(cat["series"][0]["spacing"], json!([0.5, 2.0, 2.0]));
    assert!(!cat.to_string().contains("synthetic-id"));
    let vals = get(
        &mut s,
        json!({"op":"measure","plane":"axial","index":1,"points":[[1,1],[2,1],[2,2]],"mode":"circle"}),
    );
    assert_eq!(vals["value"], 390.);
    assert_eq!(vals["length"], 0.5);
    assert_eq!(vals["angle"], 90.);
    assert_eq!(vals["roi"]["count"], 3);
    for (plane, x, y, expected) in [
        ("coronal", 1, 0, 790.),
        ("sagittal", 1, 2, -10.),
        ("axial", 0, 0, -12.),
    ] {
        let v = get(
            &mut s,
            json!({"op":"measure","plane":plane,"index":1,"points":[[x,y]]}),
        );
        assert_eq!(v["value"], expected);
    }
    let stats = get(
        &mut s,
        json!({"op":"stats","mask":true,"threshold":100,"upper":500}),
    );
    assert_eq!(stats["count"], 1);
    assert_eq!(stats["ml"], 0.002);
    let stl = s
        .execute(r#"{"op":"stl","threshold":100,"upper":500}"#, &[])
        .unwrap();
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap());
    assert_eq!(n, 8);
    assert_eq!(stl.len(), 84 + 50 * n as usize);
}
#[test]
fn irregular_stacks_stay_in_2d_and_subjects_stay_separate() {
    let mut s = Imaging::new();
    for z in [0, 2, 5] {
        add(&mut s, &ct(z, "A"))
    }
    add(&mut s, &ct(3, "B"));
    let cat = get(&mut s, json!({"op":"catalog"}));
    assert_eq!(cat["series"].as_array().unwrap().len(), 2);
    assert_eq!(cat["series"][0]["stack"], false);
    assert_eq!(
        s.execute(
            r#"{"op":"render","plane":"volume","size":64,"width":400}"#,
            &[]
        )
        .unwrap_err(),
        "geometry"
    );
    assert_eq!(
        s.execute(
            r#"{"op":"render","plane":"axial","index":2,"width":400}"#,
            &[]
        )
        .unwrap()
        .len(),
        36
    );
    assert_eq!(
        s.execute(
            r#"{"op":"render","plane":"axial","index":3,"width":400}"#,
            &[]
        )
        .unwrap_err(),
        "slice"
    );
}

#[test]
fn surface_cache_follows_selection_and_clear() {
    let mut s = Imaging::new();
    for z in [0, 2, 4] {
        add(&mut s, &ct(z, "A"))
    }
    get(&mut s, json!({"op":"catalog"}));
    let command = r#"{"op":"stl","threshold":100,"upper":500}"#;
    let full = s.execute(command, &[]).unwrap();
    let smooth = s
        .execute(
            r#"{"op":"stl","threshold":100,"upper":500,"smooth":1}"#,
            &[],
        )
        .unwrap();
    assert_ne!(full, smooth);
    assert_eq!(
        s.execute(r#"{"op":"stl","threshold":1500,"upper":1550}"#, &[])
            .unwrap_err(),
        "no_surface"
    );
    assert_eq!(s.execute(command, &[]).unwrap(), full);
    get(&mut s, json!({"op":"clear"}));
    assert_eq!(s.execute(command, &[]).unwrap_err(), "empty");
}

#[test]
fn segmentation_is_aligned_with_source_voxels() {
    let mut s = Imaging::new();
    for z in [0, 2, 4] {
        add(&mut s, &ct(z, "sample"))
    }
    get(&mut s, json!({"op":"catalog"}));
    let mut mask = [0; 27];
    mask[13] = 1;
    assert!(s.execute(r#"{"op":"segment"}"#, &mask[..25]).is_err());
    s.execute(r#"{"op":"segment"}"#, &mask).unwrap();
    let stats = get(&mut s, json!({"op":"stats","segmented":true}));
    assert_eq!(stats["count"], 1);
    assert_eq!(stats["mean"], 390.);
    let stl = s.execute(r#"{"op":"stl","segmented":true}"#, &[]).unwrap();
    assert_eq!(stl.len(), 84 + 8 * 50);
    let image = s
        .execute(
            r#"{"op":"render","plane":"coronal","width":1200,"index":1,"segmented":true}"#,
            &[],
        )
        .unwrap();
    assert!(image[16] > image[17]);
}

#[test]
fn rejects_an_unexpected_pacs_instance() {
    let mut s = Imaging::new();
    let frame = ct(0, "synthetic");
    let command = r#"{"op":"add","expected":["1.2.3","1.2.3.4","1.2.3.4.9"]}"#;
    assert_eq!(s.execute(command, &frame).unwrap_err(), "identity");
    assert_eq!(
        s.execute(r#"{"op":"catalog"}"#, &[]).unwrap_err(),
        "unsupported"
    );
}

#[test]
fn profile_heat_and_surface_share_the_same_region() {
    let mut s = Imaging::new();
    for z in [4, 0, 2] {
        add(&mut s, &ct(z, "A"))
    }
    get(&mut s, json!({"op":"catalog"}));
    for shape in ["ellipse", "rect", "polygon"] {
        let points = if shape == "polygon" {
            json!([[1, 1], [2, 1], [2, 2], [1, 2]])
        } else {
            json!([[1, 1], [2, 2]])
        };
        let mut cmd = json!({"op":"profile","region":{"shape":shape,"points":points,"first":0,"last":2},"threshold":300,"upper":500,"width":1000,"opacity":1,"mode":"band","index":1});
        let profile = get(&mut s, cmd.clone());
        assert_eq!(profile["frames"][1]["mean"], 390.);
        assert_eq!(profile["area"], 1.);
        assert_eq!(profile["selected"], 1);
        assert!((profile["ml"].as_f64().unwrap() - 0.002).abs() < 1e-7);
        cmd["op"] = json!("review");
        let rgba = s.execute(&cmd.to_string(), &[]).unwrap();
        assert_eq!(&rgba[16..20], &[251, 65, 66, 255]);
        assert_eq!(rgba[0], rgba[1]);
        cmd["op"] = json!("roi_stl");
        assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap().len(), 84 + 8 * 50);
        cmd["region"]["last"] = json!(3);
        assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap_err(), "region");
    }
}
#[test]
fn staged_comparison_keeps_indices_and_never_leaks_patient_identity() {
    let mut s = Imaging::new();
    add(&mut s, &ct(0, "private-001"));
    let initial = get(&mut s, json!({"op":"catalog"}));
    let prior = |s: &mut Imaging, data: &[u8]| {
        get(s, json!({"op":"history_begin"}));
        s.execute(r#"{"op":"history_add"}"#, data).unwrap();
        s.execute(r#"{"op":"history_commit"}"#, &[])
    };
    assert_eq!(prior(&mut s, b"x").unwrap_err(), "unsupported");
    assert_eq!(
        prior(&mut s, &ct(0, "private-001")).unwrap_err(),
        "duplicate"
    );
    let result: Value =
        serde_json::from_slice(&prior(&mut s, &ct(1, "private-002")).unwrap()).unwrap();
    assert_eq!(initial["series"][0], result["series"][0]);
    assert_ne!(
        result["series"][0]["subject"],
        result["series"][1]["subject"]
    );
    assert!(!result.to_string().contains("private-"));
}

#[test]
fn paired_sampling_and_modality_guards() {
    let mut s = Imaging::new();
    let c = get(&mut s, json!({"op":"modalities"}));
    assert_eq!(c["series"][0]["peers"], json!([1]));
    assert_eq!(c["series"][1]["unit"], "SUV BW");
    assert_eq!(c["series"][2]["stack"], false);
    assert_eq!(c["series"][3]["peers"], json!([4]));
    let probe = json!({"op":"measure","peer":1,"index":80,"plane":"axial","points":[[67,104]]});
    let m = get(&mut s, probe);
    let roi = get(
        &mut s,
        json!({"op":"measure","mode":"circle","peer":1,"index":80,"plane":"axial","points":[[67,104],[71,104]]}),
    );
    assert_eq!(roi["pairedRoi"]["count"], roi["roi"]["count"]);
    assert!(roi["pairedRoi"]["max"].as_f64().unwrap() > 7.6);
    assert!((m["pairedValue"].as_f64().unwrap() - 7.7031).abs() < 0.01);
    let m = get(
        &mut s,
        json!({"op":"measure","peer":1,"index":159,"plane":"axial","points":[[67,104]]}),
    );
    assert!(m["pairedValue"].is_null());
    let mut cmd = json!({"op":"render","plane":"axial","peer":1,"floor":0,"ceiling":8,"blend":0.8,"index":80,"center":-500,"width":1600});
    let image = s.execute(&cmd.to_string(), &[]).unwrap();
    assert_eq!(image.len(), 224 * 176 * 4);
    let k = 4 * (104 * 224 + 67);
    assert!(image[k] > image[k + 2]);
    cmd["peer"] = json!(4);
    assert_eq!(
        s.execute(&cmd.to_string(), &[]).unwrap_err(),
        "registration"
    );
    cmd["series"] = json!(3);
    cmd["index"] = json!(40);
    cmd["width"] = json!(900);
    cmd["center"] = json!(450);
    let sub = s.execute(&cmd.to_string(), &[]).unwrap();
    assert_eq!(sub[4 * (80 * 160 + 40)], 0);
    assert!(sub[4 * (80 * 160 + 80)] > 180);
}

#[test]
fn slab_bounds_and_window_functions() {
    let mut s = Imaging::new();
    for z in 0..3 {
        add(&mut s, &ct(z, "A"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let mut cmd = json!({"op":"render","plane":"axial","radius":1,"index":1,"projection":"max","center":190,"width":400,"voi":"LINEAR_EXACT"});
    for (mode, want) in [("max", 255), ("min", 0), ("mean", 128)] {
        cmd["projection"] = json!(mode);
        assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap()[16], want);
    }
    cmd["index"] = json!(0);
    assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap()[16], 64);
    cmd["radius"] = json!(0);
    cmd["center"] = json!(-10);
    cmd["width"] = json!(0.3);
    for v in ["LINEAR_EXACT", "SIGMOID"] {
        cmd["voi"] = json!(v);
        assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap()[16], 128);
    }
    cmd["voi"] = json!("LINEAR");
    assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap_err(), "window");
}

#[test]
fn detector_only_spacing_is_not_patient_calibration() {
    let mut file = ct(0, "A");
    let i = file.windows(2).position(|s| s == b"CT").unwrap();
    file[i..i + 2].copy_from_slice(b"DX");
    let i = file.windows(4).position(|s| s == [40, 0, 48, 0]).unwrap();
    file[i..i + 4].copy_from_slice(&[24, 0, 0x64, 0x11]);
    let mut s = Imaging::new();
    add(&mut s, &file);
    let c = get(&mut s, json!({"op":"catalog"}));
    assert_eq!(c["series"][0]["radiograph"], true);
    assert_eq!(c["series"][0]["calibrated"], false);
    let m = get(
        &mut s,
        json!({"op":"measure","plane":"axial","points":[[0,0],[2,0]]}),
    );
    assert_eq!(m["unit"], "px");
    assert_eq!(m["length"], 2.);
}

#[test]
fn all_orthogonal_slabs_agree_with_the_source_planes() {
    let mut s = Imaging::new();
    for z in 0..3 {
        add(&mut s, &ct(z, "A"));
    }
    get(&mut s, json!({"op":"catalog"}));
    for plane in ["axial", "coronal", "sagittal"] {
        let mut command =
            json!({"op":"render","plane":plane,"center":190,"width":410,"voi":"LINEAR_EXACT"});
        let frames: Vec<Vec<u8>> = (0..3)
            .map(|i| {
                command["index"] = json!(i);
                s.execute(&command.to_string(), &[]).unwrap()
            })
            .collect();
        for mode in ["max", "min", "mean"] {
            command["index"] = json!(1);
            command["radius"] = json!(1);
            command["projection"] = json!(mode);
            let projected = s.execute(&command.to_string(), &[]).unwrap();
            for (i, &value) in projected.iter().enumerate() {
                let samples = frames.iter().map(|f| f[i]);
                let expected = match mode {
                    "max" => samples.max().unwrap(),
                    "min" => samples.min().unwrap(),
                    _ => (samples.map(u16::from).sum::<u16>() / 3) as u8,
                };
                assert!(value.abs_diff(expected) <= 1, "{plane} {mode} {i}");
            }
        }
    }
}

#[test]
fn atlas_bakes_parent_reflection_and_active_scene() {
    let scene = json!({
      "asset":{"version":"2.0"},"scene":1,"scenes":[{"nodes":[]},{"nodes":[0]}],
      "nodes":[{"matrix":[-1,0,0,0,0,1,0,0,0,0,1,0,4,0,0,1],"children":[1]},
       {"mesh":0,"name":"Test","translation":[1,0,0]}],
      "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1},"indices":2}]}],
      "bufferViews":[{"byteLength":36},{"byteOffset":36,"byteLength":36},{"byteOffset":72,"byteLength":3}],
      "accessors":[{"componentType":5126,"count":3,"type":"VEC3","bufferView":0},
        {"componentType":5126,"count":3,"type":"VEC3","bufferView":1},
        {"componentType":5121,"count":3,"type":"SCALAR","bufferView":2}]
    });
    let mut header = serde_json::to_vec(&scene).unwrap();
    header.resize(header.len().next_multiple_of(4), 32);
    let mut data: Vec<u8> = [
        0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1.,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .collect();
    data.extend([0, 1, 2, 0]);
    let mut glb = b"glTF".to_vec();
    for w in [
        2,
        28 + header.len() as u32 + data.len() as u32,
        header.len() as u32,
    ] {
        glb.extend(w.to_le_bytes());
    }
    glb.extend(b"JSON");
    glb.extend(header);
    glb.extend((data.len() as u32).to_le_bytes());
    glb.extend([66, 73, 78, 0]);
    glb.extend(data);
    let buf = Imaging::new().execute(r#"{"op":"anatomy"}"#, &glb).unwrap();
    let length = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
    let meta: Value = serde_json::from_slice(&buf[4..4 + length]).unwrap();
    assert_eq!(meta["parts"][0]["min"], json!([2., 0., 0.]));
    assert_eq!(meta["parts"][0]["max"], json!([3., 1., 0.]));
    let faces = buf[buf.len() - 12..]
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(faces, [0, 2, 1]);
}

#[test]
fn segmentation_survives_switches_and_rejects_failed_replacements() {
    let mut engine = Imaging::new();
    for patient in ["a", "b"] {
        for z in [0, 2, 4] {
            add(&mut engine, &ct(z, patient));
        }
    }
    let cat = get(&mut engine, json!({"op":"catalog"}));
    assert_eq!(cat["series"].as_array().unwrap().len(), 2);
    let mut first = [0; 27];
    first[13] = 1;
    let mut second = first;
    second[14] = 1;
    engine
        .execute(r#"{"op":"segment","series":0}"#, &first)
        .unwrap();
    engine
        .execute(r#"{"op":"segment","series":1}"#, &second)
        .unwrap();
    assert!(engine
        .execute(r#"{"op":"segment","series":0}"#, &[2; 27])
        .is_err());
    assert_eq!(
        engine
            .execute(r#"{"op":"segment_bytes","series":0}"#, &[])
            .unwrap(),
        first
    );
    assert_eq!(
        engine
            .execute(
                r#"{"op":"segment_bytes","series":1,"start":1,"end":1}"#,
                &[]
            )
            .unwrap(),
        second[9..18]
    );
    for series in [0, 1, 0] {
        let stats = get(
            &mut engine,
            json!({"op":"stats","series":series,"segmented":true}),
        );
        assert_eq!(stats["count"], series + 1);
        assert!(engine
            .execute(
                &json!({"op":"stl","series":series,"segmented":true}).to_string(),
                &[]
            )
            .is_ok());
    }
    get(&mut engine, json!({"op":"clear_segment","series":1}));
    assert_eq!(
        engine
            .execute(r#"{"op":"segment_bytes","series":1}"#, &[])
            .unwrap_err(),
        "mask"
    );
    assert_eq!(
        engine
            .execute(r#"{"op":"segment_bytes","series":0}"#, &[])
            .unwrap(),
        first
    );
}

#[test]
fn plane_edits_follow_display_orientation_and_invalidate_surfaces() {
    let mut s = Imaging::new();
    for z in [0, 2, 4, 6, 8] {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let edit = r#"{"op":"set_segment_plane","plane":"coronal","index":1}"#;
    let read = r#"{"op":"segment_plane","plane":"sagittal","index":1}"#;
    let stl = r#"{"op":"stl","segmented":true}"#;
    let mut plane = [0; 15];
    plane[4] = 1; // z=3, x=1 in a 3x5 coronal plane
    assert_eq!(s.execute(read, &[]).unwrap(), [0; 15]);
    assert!(s.execute(edit, &[1; 14]).is_err());
    assert!(s.execute(stl, &[]).is_err());
    let undo = s.execute(edit, &plane).unwrap();
    assert_eq!(undo, [0; 15]);
    assert_eq!(s.execute(read, &[]).unwrap(), plane);
    let axial = r#"{"op":"segment_plane","plane":"axial","index":3}"#;
    assert_eq!(s.execute(axial, &[]).unwrap(), [0, 0, 0, 0, 1, 0, 0, 0, 0]);
    let before = s.execute(stl, &[]).unwrap();
    let mut invalid = plane;
    invalid[0] = 1;
    invalid[14] = 2;
    assert!(s.execute(edit, &invalid).is_err());
    assert_eq!(s.execute(read, &[]).unwrap(), plane);
    assert_eq!(s.execute(edit, &undo).unwrap(), plane);
    assert_eq!(s.execute(stl, &[]).unwrap_err(), "no_surface");
    s.execute(edit, &plane).unwrap();
    assert_eq!(s.execute(stl, &[]).unwrap(), before);
    assert_eq!(
        get(&mut s, json!({"op":"stats","segmented":true}))["count"],
        1
    );
}

#[test]
fn cropped_mesh_volume_and_mip_keep_the_same_center() {
    let mut s = Imaging::new();
    for z in [0, 2, 4, 6, 8, 10, 12] {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let mut mask = [0; 63];
    mask[13] = 1;
    s.execute(r#"{"op":"segment"}"#, &mask).unwrap();
    for plane in ["mesh", "volume", "mip"] {
        let cmd = json!({"op":"render","segmented":true,"plane":plane,"size":128,
                         "start":0,"end":2,"opacity":1,"voi":"SIGMOID"});
        let pixels = s.execute(&cmd.to_string(), &[]).unwrap();
        let rows: Vec<_> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] > 0)
            .map(|(i, _)| i / 128)
            .collect();
        assert!(!rows.is_empty(), "{plane}");
        assert_eq!(rows.first().unwrap() + rows.last().unwrap(), 127, "{plane}");
        assert!(rows.iter().all(|&row| (50..78).contains(&row)), "{plane}");
    }
}

#[test]
fn cumulative_lateral_drift_cannot_enable_3d() {
    let mut s = Imaging::new();
    for z in 0..5 {
        let mut bytes = ct(z, "synthetic");
        let old = element((0x20, 0x32), "DS", format!("0\\0\\{z}").into_bytes());
        let pos = bytes.windows(old.len()).position(|b| b == old).unwrap();
        let new = element((0x20, 0x32), "DS", format!("0.0{z}\\0\\{z}").into_bytes());
        bytes.splice(pos..pos + old.len(), new);
        add(&mut s, &bytes);
    }
    assert_eq!(
        get(&mut s, json!({"op":"catalog"}))["series"][0]["stack"],
        false
    );
    assert!(s
        .execute(r#"{"op":"render","plane":"axial","width":100}"#, &[])
        .is_ok());
    assert_eq!(
        s.execute(
            r#"{"op":"render","plane":"mip","size":64,"width":100}"#,
            &[]
        )
        .unwrap_err(),
        "geometry"
    );
}

#[test]
fn principal_mip_preserves_axes_depth_and_slab_limits() {
    let mut s = Imaging::new();
    for z in 0..5 {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    // Isolate one off-center voxel in an anisotropic volume. A second voxel
    // outside the selected slab must never show up, even in the top view.
    let mut mask = [0; 45];
    mask[3 * 9 + 2 * 3 + 2] = 1;
    mask[0] = 1;
    s.execute(r#"{"op":"segment"}"#, &mask).unwrap();
    for (yaw, pitch, dx, dy) in [
        (0, 0, 1, -1),
        (180, 0, -1, -1),
        (90, 0, -1, -1),
        (-90, 0, 1, -1),
        (0, 90, 1, -1),
        (0, -90, 1, 1),
    ] {
        let cmd = json!({"op":"render","plane":"mip","size":128,"segmented":true,
                         "start":1,"end":3,"yaw":yaw,"pitch":pitch});
        let pixels = s.execute(&cmd.to_string(), &[]).unwrap();
        let mut count = 0;
        for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
            if p[0] == 0 {
                continue;
            }
            count += 1;
            assert_eq!(*p, [255; 4]);
            assert_eq!(
                (i % 128 >= 64, i / 128 >= 64),
                (dx > 0, dy > 0),
                "{yaw}, {pitch}"
            );
        }
        assert!(count > 0);
    }
}

#[test]
fn patient_camera_reorients_all_3d_views_without_rewriting_the_mask() {
    let mut s = Imaging::new();
    for z in 0..5 {
        let mut bytes = ct(z, "synthetic");
        let old = element((0x20, 0x37), "DS", br"1\0\0\0\1\0".to_vec());
        let position = bytes.windows(old.len()).position(|b| b == old).unwrap();
        let new = element((0x20, 0x37), "DS", br"-1\0\0\0\1\0".to_vec());
        bytes.splice(position..position + old.len(), new);
        add(&mut s, &bytes);
    }
    assert_eq!(
        get(&mut s, json!({"op":"catalog"}))["series"][0]["stack"],
        true
    );
    let mut mask = [0; 45];
    mask[9 + 5] = 1;
    s.execute(r#"{"op":"segment"}"#, &mask).unwrap();
    for plane in ["mesh", "mip", "volume"] {
        for patient in [true, false] {
            let cmd = json!({"op":"render","plane":plane,"segmented":true,"size":128,
                "opacity":1,"patient_orientation":patient});
            let bytes = s.execute(&cmd.to_string(), &[]).unwrap();
            let mut count = 0;
            for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
                if pixel[0] == 0 {
                    continue;
                }
                assert_eq!((i % 128 < 64, i / 128 < 64), (patient, patient), "{plane}");
                count += 1;
            }
            assert!(count > 0, "{plane}");
        }
    }
    assert_eq!(s.execute(r#"{"op":"segment_bytes"}"#, &[]).unwrap(), mask);
}

#[test]
fn volume_lighting_does_not_sample_outside_the_selected_slab() {
    let mut s = Imaging::new();
    for z in 0..5 {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let mut mask = [0; 45];
    mask[22] = 1;
    let render = |s: &mut Imaging, m: &[u8]| {
        s.execute(r#"{"op":"segment"}"#, m).unwrap();
        s.execute(r#"{"op":"render","segmented":true,"plane":"volume","start":2,"end":2,"size":128,"opacity":1}"#,&[]).unwrap()
    };
    let before = render(&mut s, &mask);
    mask[4] = 1;
    assert_eq!(render(&mut s, &mask), before);
}

#[test]
fn physical_brush_swaps_only_the_selected_voxels() {
    let mut s = Imaging::new();
    for z in 0..5 {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let paint = r#"{"op":"segment_brush","voxel":[1,1,2],"radius_mm":1}"#;
    let undo = s.execute(paint, &[]).unwrap();
    // X spacing 0.5, Y spacing 2, Z spacing 1.
    assert_eq!(undo, [0; 5]);
    let mask = s.execute(r#"{"op":"segment_bytes"}"#, &[]).unwrap();
    let indices: Vec<_> = mask
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v > 0).then_some(i))
        .collect();
    assert_eq!(indices, [13, 21, 22, 23, 31]);
    assert!(s.execute(paint, &[]).unwrap().is_empty());
    assert!(s.execute(paint, &[2; 5]).is_err());
    assert!(s.execute(paint, &[0; 4]).is_err());
    let redo = s.execute(paint, &undo).unwrap();
    assert_eq!(redo, [1; 5]);
    assert_eq!(s.execute(paint, &redo).unwrap(), undo);
    let erase = r#"{"op":"segment_brush","voxel":[0,1,2],"radius_mm":0,"erase":true}"#;
    assert_eq!(s.execute(erase, &[]).unwrap(), [1]);
    assert_eq!(
        get(&mut s, json!({"op":"stats","segmented":true}))["count"],
        4
    );
}

#[test]
fn picks_use_render_depth_and_ignore_empty_pixels() {
    let mut s = Imaging::new();
    for z in 0..5 {
        add(&mut s, &ct(z, "synthetic"));
    }
    get(&mut s, json!({"op":"catalog"}));
    let mut mask = [0; 45];
    mask[22] = 1;
    s.execute(r#"{"op":"segment"}"#, &mask).unwrap();
    for (plane, yaw) in [("mesh", 0), ("volume", 0), ("mip", 0), ("mip", 27)] {
        let mut cmd = json!({"op":"pick","plane":plane,"segmented":true,"size":129,
            "yaw":yaw,"points":[[64,64]]});
        let hit = get(&mut s, cmd.clone());
        if plane == "mesh" {
            assert_eq!(hit[0], 1);
            assert_eq!(hit[2], 2);
        } else {
            assert_eq!(hit, json!([1, 1, 2]));
        }
        cmd["points"] = json!([[0, 0]]);
        assert_eq!(get(&mut s, cmd.clone()), Value::Null);
        cmd["points"] = json!([[129, 5]]);
        assert_eq!(s.execute(&cmd.to_string(), &[]).unwrap_err(), "point");
    }
}

#[test]
fn metadata_export_preserves_original_and_pixel_data() {
    let original = ct(2, "synthetic");
    let mut session = Imaging::new();
    let inspect = |session: &mut Imaging, file: &[u8]| -> Value {
        serde_json::from_slice(&session.execute(r#"{"op":"metadata"}"#, file).unwrap()).unwrap()
    };
    let tag_value = |rows: Value| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|row| row["tag"] == json!([16, 32]))
            .unwrap()["value"]
            .clone()
    };
    let revised = session
        .execute(
            r#"{"op":"metadata_export","edits":[{"tag":[16,32],"value":"trial-id"}]}"#,
            &original,
        )
        .unwrap();
    assert_eq!(tag_value(inspect(&mut session, &original)), "synthetic");
    assert_eq!(tag_value(inspect(&mut session, &revised)), "trial-id");
    let before = dicom_object::from_reader(original.as_slice()).unwrap();
    let after = dicom_object::from_reader(revised.as_slice()).unwrap();
    assert_eq!(
        before.element_by_name("PixelData").unwrap(),
        after.element_by_name("PixelData").unwrap()
    );
    assert!(session
        .execute(
            r#"{"op":"metadata_export","edits":[{"tag":[40,16],"value":"2"}]}"#,
            &original
        )
        .is_err());
}

#[test]
fn nested_metadata_edit_targets_only_the_selected_item() {
    let mut data = ct(0, "original");
    let name = element((16, 16), "PN", b"Example".to_vec());
    let mut item = vec![0xfe, 0xff, 0x00, 0xe0];
    item.extend((name.len() as u32).to_le_bytes());
    item.extend(name);
    data.extend([0x40, 0, 0x75, 2, b'S', b'Q', 0, 0]);
    data.extend((2 * item.len() as u32).to_le_bytes());
    data.extend(&item);
    data.extend(&item);
    let mut s = Imaging::new();
    let output=s.execute(r#"{"op":"metadata_export","edits":[{"parents":[[[64,629],1]],"tag":[16,16],"value":"Corrected"}]}"#,&data).unwrap();
    let info: Value =
        serde_json::from_slice(&s.execute(r#"{"op":"metadata"}"#, &output).unwrap()).unwrap();
    let sequence = info
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["keyword"] == "RequestAttributesSequence")
        .unwrap();
    assert_eq!(sequence["items"][0][0]["value"], "Example");
    assert_eq!(sequence["items"][1][0]["value"], "Corrected");
}

#[test]
fn header_handles_truncated_pixels_and_vendor_charsets() {
    for (label, raw, expected) in [
        ("CP949", vec![0xb0, 0xa1], "가"),
        ("EUC-KR", vec![0xb0, 0xa1], "가"),
        ("SHIFT JIS", vec![0x82, 0xa0], "あ"),
        ("LATIN 1", vec![0xe9, b' '], "é"),
    ] {
        let mut file = ct(0, "xx");
        let offset = 144 + u32::from_le_bytes(file[140..144].try_into().unwrap()) as usize;
        let id = file
            .windows(8)
            .position(|s| s == b"\x10\0\x20\0LO\x02\0")
            .unwrap()
            + 8;
        file[id..id + 2].copy_from_slice(&raw);
        file.splice(
            offset..offset,
            element((8, 5), "CS", label.as_bytes().to_vec()),
        );
        let mut engine = Imaging::new();
        let read = |engine: &mut Imaging, op: &str, data: &[u8]| {
            String::from_utf8(engine.execute(&json!({"op":op}).to_string(), data).unwrap()).unwrap()
        };
        assert!(
            read(&mut engine, "metadata", &file).contains(expected),
            "{label}"
        );
        file.truncate(file.len() - 2);
        assert!(
            read(&mut engine, "header", &file).contains(expected),
            "{label}"
        );
    }
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}
fn package(entries: &[&[u8]]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (i, b) in entries.iter().enumerate() {
        zip.start_file(format!("nested/{i}"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
#[test]
fn compressed_inputs_and_original_export() {
    let original = ct(1, "private-id");
    let mut tar = tar::Builder::new(Vec::new());
    let mut h = tar::Header::new_gnu();
    h.set_size(original.len() as u64);
    h.set_mode(0o600);
    h.set_cksum();
    tar.append_data(&mut h, "no-extension", &original[..])
        .unwrap();
    let tar = tar.into_inner().unwrap();
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    writer
        .push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file("scan"),
            Some(&original[..]),
        )
        .unwrap();
    let seven = writer.finish().unwrap().into_inner();
    let mut xz =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    xz.write_all(&tar).unwrap();
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    bz.write_all(&tar).unwrap();
    for input in [
        xz.finish().unwrap(),
        bz.finish().unwrap(),
        gzip(&original),
        gzip(&tar),
        tar,
        seven,
        package(&[&gzip(&original)]),
    ] {
        let mut s = Imaging::new();
        add(&mut s, &input);
        assert_eq!(
            get(&mut s, json!({"op":"catalog"}))["series"][0]["dims"][2],
            1
        );
        let pgm = s.execute(r#"{"op":"export_pgm"}"#, &[]).unwrap();
        assert!(pgm.starts_with(b"P5\n"));
        let pixels = s.execute(r#"{"op":"export_pixels"}"#, &[]).unwrap();
        assert!(!pixels.is_empty());
        let data = s.execute(r#"{"op":"export_zip"}"#, &input).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(&data)).unwrap();
        assert_eq!(zip.len(), 2);
        let mut restored = Vec::new();
        use std::io::Read;
        let mut entry = zip.by_index(0).unwrap();
        assert!(entry.name().starts_with("Study-0001/Series-0001/"));
        entry.read_to_end(&mut restored).unwrap();
        assert_eq!(restored, original);
        drop(entry);
        let mut manifest = String::new();
        zip.by_name("manifest.json")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        assert!(!manifest.contains("private-id"));
        let mut reopened = Imaging::new();
        add(&mut reopened, &data);
        assert_eq!(
            get(&mut reopened, json!({"op":"catalog"}))["series"][0]["dims"][2],
            1
        );
    }
}
#[test]
fn failed_nested_archive_rolls_back() {
    let mut s = Imaging::new();
    add(&mut s, &ct(0, "a"));
    let broken = package(&[&ct(1, "a"), b"\x1f\x8bcorrupt"]);
    assert!(s.execute(r#"{"op":"add"}"#, &broken).is_err());
    let mut deep = ct(1, "a");
    for _ in 0..5 {
        deep = gzip(&deep)
    }
    assert!(s.execute(r#"{"op":"add"}"#, &deep).is_err());
    assert_eq!(
        get(&mut s, json!({"op":"catalog"}))["series"][0]["dims"][2],
        1
    );
}

#[test]
fn network_dataset_document_and_multi_export() {
    let mut engine = Imaging::new();
    let mut original = ct(1, "local");
    let start = 144 + u32::from_le_bytes(original[140..144].try_into().unwrap()) as usize;
    add(&mut engine, &original[start..]);
    assert_eq!(
        get(&mut engine, json!({"op":"catalog"}))["series"][0]["dims"][2],
        1
    );
    engine.execute(r#"{"op":"export_begin"}"#, &[]).unwrap();
    for _ in 0..2 {
        engine.execute(r#"{"op":"export_add"}"#, &original).unwrap();
    }
    let zip = engine.execute(r#"{"op":"export_finish"}"#, &[]).unwrap();
    let files = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    assert_eq!(files.len(), 3);
    assert_ne!(files.file_names().next(), files.file_names().nth(1));
    original.truncate(original.len() - 30);
    original.extend(element((0x42, 0x11), "OB", b"%PDF-1.7".to_vec()));
    original.extend(element((0x42, 0x12), "LO", b"application/pdf".to_vec()));
    assert_eq!(
        engine
            .execute(r#"{"op":"document_pdf"}"#, &original)
            .unwrap(),
        b"%PDF-1.7"
    );
}

#[test]
fn floating_point_pixels_preserve_fractions() {
    for bits in [32, 64] {
        let mut file = ct(1, "local");
        file.truncate(file.len() - 30);
        let at = file
            .windows(8)
            .position(|b| b == b"\x28\0\0\x01US\x02\0")
            .unwrap();
        file[at + 8] = bits;
        let (tag, vr, data) = if bits == 32 {
            (8, "OF", 1.25f32.to_le_bytes().repeat(9))
        } else {
            (9, "OD", 1.25f64.to_le_bytes().repeat(9))
        };
        file.extend(element((0x7fe0, tag), vr, data));
        let mut engine = Imaging::new();
        add(&mut engine, &file);
        get(&mut engine, json!({"op":"catalog"}));
        assert_eq!(
            engine.execute(r#"{"op":"export_pixels"}"#, &[]).unwrap(),
            b"-7.5 -7.5 -7.5\n".repeat(3)
        );
    }
}

#[test]
fn folder_index_and_raw_are_local_and_exact() {
    let file = ct(1, "not-for-index");
    let mut engine = Imaging::new();
    let index = engine.execute(r#"{"op":"folder_info"}"#, &file).unwrap();
    let info: Value = serde_json::from_slice(&index).unwrap();
    assert_eq!(info["dims"], json!([3, 3, 1]));
    assert_eq!(info["key"].as_str().unwrap().len(), 64);
    assert!(!info.to_string().contains("not-for-index"));
    add(&mut engine, &file);
    get(&mut engine, json!({"op":"catalog"}));
    let bytes = engine.execute(r#"{"op":"export_raw"}"#, &[]).unwrap();
    assert_eq!(bytes.len(), 36);
    assert_eq!(&bytes[16..20], &190f32.to_le_bytes());
    assert!(engine
        .execute(r#"{"op":"export_raw","index":1}"#, &[])
        .is_err());
}

#[test]
fn reject_invalid_frame_count_before_indexing_or_decoding() {
    for bad in ["-1", "0", "oops", "18446744073709551616"] {
        let mut data = ct(0, "local");
        let at = data.len() - 30;
        data.splice(at..at, element((0x28, 8), "IS", bad.as_bytes().to_vec()));
        for op in ["folder_info", "add"] {
            assert_eq!(
                Imaging::new()
                    .execute(&json!({"op":op}).to_string(), &data)
                    .unwrap_err(),
                "limit"
            );
        }
    }
}

#[test]
fn repeated_source_is_not_an_extra_slice_and_failed_archives_do_not_pin_digests() {
    let mut engine = Imaging::new();
    let a = ct(0, "test");
    let b = ct(1, "test");
    add(&mut engine, &a);
    let bad = package(&[&b, b"\x1f\x8bbad"]);
    assert!(engine.execute(r#"{"op":"add"}"#, &bad).is_err());
    add(&mut engine, &package(&[&a, &b]));
    let catalog = get(&mut engine, json!({"op":"catalog"}));
    assert_eq!(catalog["duplicates"], 1);
    assert_eq!(catalog["series"][0]["dims"][2], 2);
}
#[test]
fn range_mip_and_picks_agree_for_principal_and_oblique_rays() {
    let mut engine = Imaging::new();
    for z in 0..5 {
        add(&mut engine, &ct(z, "test"))
    }
    get(&mut engine, json!({"op":"catalog"}));
    for yaw in [0, 29] {
        let mut cmd = json!({"op":"render","plane":"mip","size":65,"center":200,"width":400,"yaw":yaw,"pitch":90,"threshold":150,"upper":250,"mip_range":true});
        let pixels = engine.execute(&cmd.to_string(), &[]).unwrap();
        assert!(pixels[(32 * 65 + 32) * 4] > 0);
        cmd["op"] = json!("pick");
        cmd["points"] = json!([[32, 32]]);
        assert_eq!(get(&mut engine, cmd.clone()), json!([1, 1, 1]));
        cmd["threshold"] = json!(200);
        assert_eq!(get(&mut engine, cmd), Value::Null);
    }
}

use dicom_core::Tag;
use dicom_object::mem::InMemDicomObject;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Orthanc,
    DicomWeb,
    Dimse,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Search,
    Retrieve,
    Store,
    Worklist,
}
#[derive(Clone, Debug)]
pub struct Config {
    pub protocol: Protocol,
    pub action: Action,
    pub endpoint: String,
    pub path: Option<PathBuf>,
    pub uid: Option<String>,
    pub query: Value,
    pub calling: String,
    pub called: String,
}
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Http(String),
    Dicom(String),
    Invalid(String),
    Status(String),
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
fn bad(s: &str) -> Error {
    Error::Invalid(s.into())
}
fn part10(path: &Path) -> Result<(InMemDicomObject, Vec<u8>), Error> {
    let bytes = fs::read(path)?;
    let obj =
        dicom_object::from_reader(bytes.as_slice()).map_err(|e| Error::Dicom(e.to_string()))?;
    Ok((obj.into_inner(), bytes))
}
fn attr(ds: &InMemDicomObject, tag: Tag) -> String {
    ds.element(tag)
        .ok()
        .and_then(|e| e.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}
pub fn run(c: &Config) -> Result<Vec<Value>, Error> {
    if c.action == Action::Worklist && c.protocol != Protocol::Dimse {
        return Err(bad("worklist requires DIMSE"));
    }
    if c.action == Action::Retrieve {
        let uid = c
            .uid
            .as_deref()
            .ok_or_else(|| bad("retrieve requires study UID"))?;
        if !valid_uid(uid)
            || !c.query.is_null() && !c.query.as_object().is_some_and(|m| m.is_empty())
        {
            return Err(bad(
                "retrieve requires one valid Study Instance UID and no query",
            ));
        }
        let dest = c
            .path
            .as_deref()
            .ok_or_else(|| bad("retrieve requires output path"))?;
        if dest.exists() {
            return Err(bad("retrieve output already exists"));
        }
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !parent.is_dir() {
            return Err(bad("retrieve output parent does not exist"));
        }
        let stage = parent.join(format!(".openhealth-archive-{}-stage", std::process::id()));
        if stage.exists() {
            return Err(bad("retrieve staging path already exists"));
        }
        fs::create_dir(&stage)?;
        let guard = StageDir(stage.clone());
        let mut staged = c.clone();
        staged.path = Some(stage.clone());
        let result = match c.protocol {
            Protocol::Orthanc => orthanc(&staged),
            Protocol::DicomWeb => web(&staged),
            Protocol::Dimse => dimse::dimse(&staged),
        };
        match result {
            Ok(items) => {
                let mut seen = std::collections::HashSet::new();
                let staged_files = files(&stage)?;
                for p in &staged_files {
                    let (ds, _) = part10(p)?;
                    let sop = attr(&ds, Tag(8, 0x18));
                    if attr(&ds, Tag(0x20, 0x0d)) != uid || sop.is_empty() || !seen.insert(sop) {
                        return Err(bad("unexpected or duplicate instance"));
                    }
                }
                if staged_files.is_empty() {
                    return Err(bad("empty study"));
                }
                fs::rename(&stage, dest)?;
                drop(guard);
                Ok(items)
            }
            Err(e) => Err(e),
        }
    } else {
        match c.protocol {
            Protocol::Orthanc => orthanc(c),
            Protocol::DicomWeb => web(c),
            Protocol::Dimse => dimse::dimse(c),
        }
    }
}
struct StageDir(PathBuf);
impl Drop for StageDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn valid_uid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.split('.').all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'))
        })
}
fn files(p: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut out = Vec::new();
    if p.is_file() {
        out.push(p.into())
    } else {
        for e in fs::read_dir(p)? {
            let e = e?;
            if e.file_type()?.is_file() {
                out.push(e.path())
            }
        }
    }
    out.sort();

    if out.is_empty() {
        return Err(bad("empty input"));
    }
    Ok(out)
}
fn http(
    url: &str,
    method: &str,
    body: Option<Vec<u8>>,
    content: &str,
) -> Result<(u16, Vec<u8>), Error> {
    http_accept(url, method, body, content, content)
}
fn http_accept(
    url: &str,
    method: &str,
    body: Option<Vec<u8>>,
    content: &str,
    accept: &str,
) -> Result<(u16, Vec<u8>), Error> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| Error::Http(e.to_string()))?;
    let method =
        reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| Error::Http(e.to_string()))?;
    let mut request = client
        .request(method, url)
        .header(reqwest::header::ACCEPT, accept);
    if let Some(b) = body {
        request = request
            .header(reqwest::header::CONTENT_TYPE, content)
            .body(b)
    }
    let response = request.send().map_err(|e| Error::Http(e.to_string()))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(Error::Status(format!("HTTP {status}")));
    }
    let bytes = response
        .bytes()
        .map_err(|e| Error::Http(e.to_string()))?
        .to_vec();
    Ok((status, bytes))
}
fn endpoint(c: &Config) -> String {
    c.endpoint.trim_end_matches('/').into()
}
fn orthanc(c: &Config) -> Result<Vec<Value>, Error> {
    let base = endpoint(c);
    match c.action {
        Action::Search => {
            let q = if c.query.is_object() {
                c.query.clone()
            } else {
                Value::Object(Default::default())
            };
            let (_, b) = http(
                &format!("{base}/tools/find"),
                "POST",
                Some(
                    serde_json::to_vec(
                        &serde_json::json!({"Level":"Study","Query":q,"Expand":true}),
                    )
                    .unwrap(),
                ),
                "application/json",
            )?;
            serde_json::from_slice(&b).map_err(|e| Error::Http(e.to_string()))
        }
        Action::Retrieve => {
            let uid = c.uid.as_deref().ok_or_else(|| bad("uid"))?;
            let(_,b)=http(&format!("{base}/tools/find"),"POST",Some(serde_json::to_vec(&serde_json::json!({"Level":"Study","Query":{"StudyInstanceUID":uid},"Expand":true})).unwrap()),"application/json")?;
            let studies: Vec<Value> =
                serde_json::from_slice(&b).map_err(|e| Error::Http(e.to_string()))?;
            let mut out = Vec::new();
            for st in studies {
                let id = st["ID"].as_str().ok_or_else(|| bad("study id"))?;
                let (_, instances) = http(
                    &format!("{base}/studies/{id}/instances"),
                    "GET",
                    None,
                    "application/json",
                )?;
                for ins in serde_json::from_slice::<Vec<Value>>(&instances)
                    .map_err(|e| Error::Http(e.to_string()))?
                {
                    let id = ins["ID"].as_str().ok_or_else(|| bad("instance id"))?;
                    let (_, data) = http(
                        &format!("{base}/instances/{id}/file"),
                        "GET",
                        None,
                        "application/dicom",
                    )?;
                    let ds = dicom_object::from_reader(data.as_slice())
                        .map_err(|e| Error::Dicom(e.to_string()))?;
                    if attr(&ds, Tag(0x20, 0x0d)) != uid {
                        return Err(bad("unexpected study"));
                    }
                    out.push(serde_json::json!({"bytes":data.len(),"sop":attr(&ds,Tag(8,0x18))}));
                    write_retrieved(c, &out.len(), &data)?;
                }
            }

            if out.is_empty() {
                return Err(bad("empty study"));
            }
            Ok(out)
        }
        Action::Store => {
            let p = c.path.as_deref().ok_or_else(|| bad("path"))?;
            let mut out = Vec::new();
            for f in files(p)? {
                let (_, b) = part10(&f)?;
                let (_, r) = http_accept(
                    &format!("{base}/instances"),
                    "POST",
                    Some(b),
                    "application/dicom",
                    "application/json",
                )?;
                let v: Value =
                    serde_json::from_slice(&r).map_err(|e| Error::Http(e.to_string()))?;
                if v["Status"] != "Success" {
                    return Err(bad("store unconfirmed"));
                }
                out.push(v)
            }
            Ok(out)
        }
        Action::Worklist => Err(bad("worklist requires DIMSE")),
    }
}
fn write_retrieved(c: &Config, n: &usize, b: &[u8]) -> Result<(), Error> {
    if let Some(p) = &c.path {
        fs::create_dir_all(p)?;
        fs::write(p.join(format!("{n:08}.dcm")), b)?
    }
    Ok(())
}
fn web(c: &Config) -> Result<Vec<Value>, Error> {
    let base = endpoint(c);
    match c.action {
        Action::Search => {
            let mut out = Vec::new();
            let mut offset = 0usize;
            let limit = 100usize;
            loop {
                let mut u = Url::parse(&format!("{base}/studies"))
                    .map_err(|e| Error::Http(e.to_string()))?;
                if let Some(q) = c.query.as_object() {
                    for (k, v) in q {
                        u.query_pairs_mut().append_pair(
                            k,
                            &v.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| v.to_string()),
                        );
                    }
                }
                u.query_pairs_mut()
                    .append_pair("limit", &limit.to_string())
                    .append_pair("offset", &offset.to_string());
                let (_, b) = http_accept(
                    u.as_str(),
                    "GET",
                    None,
                    "application/dicom+json",
                    "application/dicom+json",
                )?;
                let page: Vec<Value> =
                    serde_json::from_slice(&b).map_err(|e| Error::Http(e.to_string()))?;
                let n = page.len();
                out.extend(page);
                if n < limit {
                    break;
                }
                offset = offset
                    .checked_add(n)
                    .ok_or_else(|| bad("QIDO offset overflow"))?;
            }
            Ok(out)
        }
        Action::Retrieve => {
            let uid = c.uid.as_deref().ok_or_else(|| bad("uid"))?;
            let (_, b) = http_accept(
                &format!("{base}/studies/{uid}"),
                "GET",
                None,
                "multipart/related; type=\"application/dicom\"",
                "multipart/related; type=\"application/dicom\"",
            )?;
            let parts = multipart(&b)?;
            let mut out = Vec::new();
            for data in parts {
                let ds = dicom_object::from_reader(data.as_slice())
                    .map_err(|e| Error::Dicom(e.to_string()))?;
                if attr(&ds, Tag(0x20, 0x0d)) != uid {
                    return Err(bad("unexpected study"));
                }
                out.push(serde_json::json!({"sop":attr(&ds,Tag(8,0x18))}));
                write_retrieved(c, &out.len(), &data)?;
            }

            if out.is_empty() {
                return Err(bad("empty study"));
            }
            Ok(out)
        }
        Action::Store => {
            let p = c.path.as_deref().ok_or_else(|| bad("path"))?;
            let mut out = Vec::new();
            for f in files(p)? {
                let (ds, b) = part10(&f)?;
                let uid = attr(&ds, Tag(8, 0x18));
                let boundary = format!("openhealth-{}-{}", std::process::id(), out.len());
                let mut body = Vec::new();
                body.extend_from_slice(
                    format!("--{boundary}\r\nContent-Type: application/dicom\r\n\r\n").as_bytes(),
                );
                body.extend_from_slice(&b);
                body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                let (_, r) = http_accept(
                    &format!("{base}/studies"),
                    "POST",
                    Some(body),
                    &format!("multipart/related; type=\"application/dicom\"; boundary={boundary}"),
                    "application/dicom+json",
                )?;
                let v: Value =
                    serde_json::from_slice(&r).map_err(|e| Error::Http(e.to_string()))?;
                if !stow_confirms(&v, &uid) {
                    return Err(bad("STOW did not confirm requested SOP instance"));
                }
                out.push(v)
            }
            Ok(out)
        }
        Action::Worklist => Err(bad("worklist requires DIMSE")),
    }
}
fn multipart(b: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let first = b
        .windows(2)
        .position(|x| x == b"\r\n")
        .ok_or_else(|| bad("multipart boundary"))?;
    let boundary = &b[..first];
    if !boundary.starts_with(b"--") || boundary.len() < 3 {
        return Err(bad("multipart boundary"));
    }
    let mut out = Vec::new();
    let mut pos = first + 2;
    let mut closed = false;
    while pos < b.len() {
        if b.get(pos..pos + 2) == Some(b"--") {
            break;
        }
        let h = b[pos..]
            .windows(4)
            .position(|x| x == b"\r\n\r\n")
            .ok_or_else(|| bad("multipart headers"))?;
        pos += h + 4;
        let marker = [b"\r\n".as_slice(), boundary].concat();
        let end = b[pos..]
            .windows(marker.len())
            .position(|x| x == marker)
            .ok_or_else(|| bad("multipart part"))?
            + pos;
        if end > pos {
            out.push(b[pos..end].to_vec())
        }
        pos = end + marker.len();
        if b.get(pos..pos + 2) == Some(b"--") {
            closed = true;
            break;
        }
        if b.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2
        }
    }

    if out.is_empty() {
        return Err(bad("empty multipart"));
    }
    if !closed {
        return Err(bad("incomplete multipart"));
    }
    Ok(out)
}
fn stow_confirms(v: &Value, uid: &str) -> bool {
    let failed = v
        .get("FailedSOPSequence")
        .or_else(|| v.pointer("/00081198/Value"));
    if failed.is_some_and(|x| x.as_array().is_some_and(|a| !a.is_empty())) {
        return false;
    }
    let refs = v
        .get("ReferencedSOPSequence")
        .or_else(|| v.pointer("/00081199/Value"));
    refs.and_then(Value::as_array).is_some_and(|a| {
        a.iter()
            .any(|item| item.pointer("/00081155/Value/0").and_then(Value::as_str) == Some(uid))
    })
}

mod dimse;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
    };
    #[test]
    fn parses_binary_multipart_without_text_roundtrip() {
        let b = b"--xx\r\nContent-Type: application/dicom\r\n\r\n\0DICM\xff\r\n--xx--\r\n";
        assert_eq!(multipart(b).unwrap(), vec![b"\0DICM\xff".to_vec()]);
        assert!(multipart(&b[..b.len() - 4]).is_err());
    }
    #[test]
    fn validates_uid_padding_rules() {
        assert!(valid_uid("1.2.840.10008"));
        assert!(!valid_uid("1.02.3"));
        assert!(!valid_uid("1..3"));
        assert!(!valid_uid("1.2x"));
    }
    #[test]
    fn orthanc_search_uses_synthetic_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut length = 0usize;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            assert!(String::from_utf8_lossy(&body).contains("Study"));
            let reply = b"[]";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            )
            .unwrap();
            stream.write_all(reply).unwrap();
        });
        let c = Config {
            protocol: Protocol::Orthanc,
            action: Action::Search,
            endpoint: format!("http://{addr}"),
            path: None,
            uid: None,
            query: serde_json::json!({"PatientID":"P1"}),
            calling: "OPENHEALTH".into(),
            called: "ANY-SCP".into(),
        };
        assert_eq!(run(&c).unwrap(), Vec::<Value>::new());
        server.join().unwrap();
    }
    fn serve_one(listener: &TcpListener, body: &[u8]) -> String {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = line.clone();
        let mut length = 0usize;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
        }
        let mut reqbody = vec![0; length];
        reader.read_exact(&mut reqbody).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        request
    }
    #[test]
    fn orthanc_retrieve_stages_validated_instance() {
        let temp = tempfile::tempdir().unwrap();
        let mut ds = dicom_object::mem::InMemDicomObject::new_empty();
        ds.put_str(Tag(0x0020, 0x000d), dicom_core::VR::UI, "1.2.3");
        ds.put_str(
            Tag(0x0008, 0x0016),
            dicom_core::VR::UI,
            "1.2.840.10008.5.1.4.1.1.1",
        );
        ds.put_str(Tag(0x0008, 0x0018), dicom_core::VR::UI, "1.2.3.4");
        let file = ds
            .with_meta(
                dicom_object::FileMetaTableBuilder::default()
                    .transfer_syntax("1.2.840.10008.1.2.1")
                    .media_storage_sop_class_uid("1.2.840.10008.5.1.4.1.1.1")
                    .media_storage_sop_instance_uid("1.2.3.4"),
            )
            .unwrap();
        let fixture = temp.path().join("fixture.dcm");
        file.write_to_file(&fixture).unwrap();
        let bytes = fs::read(fixture).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            assert!(serve_one(&listener, br#"[{"ID":"study-id"}]"#).starts_with("POST /tools/find"));
            assert!(serve_one(&listener, br#"[{"ID":"instance-id"}]"#)
                .starts_with("GET /studies/study-id/instances"));
            assert!(serve_one(&listener, &bytes).starts_with("GET /instances/instance-id/file"));
        });
        let dest = temp.path().join("retrieved");
        let c = Config {
            protocol: Protocol::Orthanc,
            action: Action::Retrieve,
            endpoint: format!("http://{addr}"),
            path: Some(dest.clone()),
            uid: Some("1.2.3".into()),
            query: Value::Null,
            calling: "OPENHEALTH".into(),
            called: "ANY-SCP".into(),
        };
        let out = run(&c).unwrap();
        server.join().unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(fs::read_dir(dest).unwrap().count(), 1);
    }
}

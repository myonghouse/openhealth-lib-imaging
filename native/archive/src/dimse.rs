//! Study Root C-FIND/C-GET, MWL and C-STORE. A C-GET association also
//! receives storage requests, with the client acting as the storage SCP.
use super::{bad, files, write_retrieved, Action, Config, Error};
use dicom_core::{
    dictionary::{DataDictionary, DataDictionaryEntry},
    DataElement, PrimitiveValue, Tag, VR,
};
use dicom_object::{FileMetaTableBuilder, InMemDicomObject as Object};
use dicom_transfer_syntax_registry::{TransferSyntaxIndex, TransferSyntaxRegistry};
use dicom_ul::pdu::*;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::Read,
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};
type Result<T> = std::result::Result<T, Error>;
const EXPLICIT: &str = "1.2.840.10008.1.2.1";
const IMPLICIT: &str = "1.2.840.10008.1.2";
const FIND: &str = "1.2.840.10008.5.1.4.1.2.2.1";
const GET: &str = "1.2.840.10008.5.1.4.1.2.2.3";
const MWL: &str = "1.2.840.10008.5.1.4.31";
const LIMIT: u32 = 1 << 20;
fn err(e: impl std::fmt::Display) -> Error {
    Error::Dicom(e.to_string())
}
fn send(s: &mut TcpStream, p: Pdu) -> Result<()> {
    write_pdu(s, &p).map_err(err)
}
fn read(s: &mut TcpStream) -> Result<Pdu> {
    let mut h = [0; 6];
    s.read_exact(&mut h)?;
    let len = u32::from_be_bytes(h[2..].try_into().unwrap());
    if len > LIMIT {
        return Err(bad("PDU exceeds negotiated size"));
    }
    let mut b = h.to_vec();
    b.resize(6 + len as usize, 0);
    s.read_exact(&mut b[6..])?;
    read_pdu(&b[..], LIMIT, true)
        .map_err(err)?
        .ok_or_else(|| bad("incomplete PDU"))
}
struct Link {
    socket: TcpStream,
    accepted: Vec<PresentationContextResult>,
    queue: VecDeque<PDataValue>,
    chunk: usize,
    classes: Vec<String>,
}
impl Link {
    fn connect(c: &Config, sop: &str, syntax: &str) -> Result<Self> {
        let url = url::Url::parse(&c.endpoint).map_err(err)?;
        if url.scheme() != "dimse"
            || [&c.calling, &c.called]
                .iter()
                .any(|t| t.trim().is_empty() || t.len() > 16 || !t.is_ascii())
        {
            return Err(bad("invalid DIMSE endpoint or AE"));
        }
        let host = url.host_str().ok_or_else(|| bad("missing host"))?;
        let mut socket = (host, url.port().unwrap_or(104))
            .to_socket_addrs()?
            .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(10)).ok())
            .ok_or_else(|| bad("association connection failed"))?;
        socket.set_read_timeout(Some(Duration::from_secs(60)))?;
        socket.set_write_timeout(Some(Duration::from_secs(60)))?;
        let mut vars = vec![
            UserVariableItem::MaxLength(LIMIT),
            UserVariableItem::ImplementationClassUID(
                "2.25.283219805068273056841420047193242497".into(),
            ),
        ];
        let mut classes = vec![sop.to_owned()];
        if sop == GET {
            // Standard storage SOP classes supported for incoming suboperations.
            for suffix in [
                "1", "1.1", "1.1.1", "1.2", "1.2.1", "1.3", "1.3.1", "2", "2.1", "2.2", "3.1", "4",
                "4.1", "4.2", "4.3", "4.4", "6.1", "6.2", "7", "7.1", "7.2", "7.3", "7.4", "9.1.1",
                "9.1.2", "9.1.3", "11.1", "11.2", "11.3", "11.4", "12.1", "12.1.1", "12.2",
                "12.2.1", "13.1.3", "13.1.4", "13.1.5", "20", "66", "66.1", "66.2", "66.3", "66.4",
                "66.5", "67", "77.1.1", "77.1.2", "77.1.4", "77.1.5.1", "77.1.5.2", "77.1.5.4",
                "77.1.6", "88.11", "88.22", "88.33", "88.34", "88.40", "88.50", "88.59", "88.67",
                "104.1", "104.2", "104.3", "128", "128.1", "130", "481.1", "481.2", "481.3",
                "481.4", "481.5", "481.6", "481.7", "481.8", "481.9",
            ] {
                let uid = format!("1.2.840.10008.5.1.4.1.1.{suffix}");
                let mut role = (uid.len() as u16).to_be_bytes().to_vec();
                role.extend(uid.as_bytes());
                role.extend([0, 1]);
                vars.push(UserVariableItem::Unknown(0x54, role));
                classes.push(uid);
            }
        }
        let contexts = classes
            .iter()
            .enumerate()
            .map(|(i, uid)| PresentationContextProposed {
                id: (2 * i + 1) as u8,
                abstract_syntax: uid.clone(),
                transfer_syntaxes: if c.action == Action::Store {
                    vec![syntax.into()]
                } else {
                    vec![EXPLICIT.into(), IMPLICIT.into()]
                },
            })
            .collect();
        send(
            &mut socket,
            Pdu::AssociationRQ(AssociationRQ {
                protocol_version: 1,
                calling_ae_title: c.calling.clone(),
                called_ae_title: c.called.clone(),
                application_context_name: "1.2.840.10008.3.1.1.1".into(),
                presentation_contexts: contexts,
                user_variables: vars,
            }),
        )?;
        let Pdu::AssociationAC(ac) = read(&mut socket)? else {
            return Err(bad("association refused"));
        };
        let max = ac
            .user_variables
            .iter()
            .find_map(|v| {
                if let UserVariableItem::MaxLength(n) = v {
                    Some(*n)
                } else {
                    None
                }
            })
            .unwrap_or(16384);
        let chunk = if max == 0 {
            65536
        } else {
            max.min(65536)
                .checked_sub(6)
                .filter(|x| *x > 0)
                .ok_or_else(|| bad("PDU limit"))? as usize
        };
        let accepted = ac
            .presentation_contexts
            .into_iter()
            .filter(|p| p.reason == PresentationContextResultReason::Acceptance)
            .collect();
        let link = Self {
            socket,
            accepted,
            chunk,
            classes,
            queue: VecDeque::new(),
        };
        let ts = link.syntax(1)?;
        if (c.action == Action::Store && ts != syntax)
            || (c.action != Action::Store && !matches!(ts, EXPLICIT | IMPLICIT))
        {
            return Err(bad("unexpected syntax"));
        }
        Ok(link)
    }
    fn syntax(&self, id: u8) -> Result<&str> {
        self.accepted
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.transfer_syntax.as_str())
            .ok_or_else(|| bad("presentation context rejected"))
    }
    fn put(&mut self, id: u8, cmd: bool, obj: &Object) -> Result<()> {
        let mut b = vec![];
        let ts = if cmd { IMPLICIT } else { self.syntax(id)? };
        obj.write_dataset_with_ts(
            &mut b,
            TransferSyntaxRegistry
                .get(ts)
                .ok_or_else(|| bad("unsupported encoding"))?,
        )
        .map_err(err)?;
        if b.is_empty() {
            return Err(bad("empty DIMSE dataset"));
        }
        let mut chunks = b.chunks(self.chunk).peekable();
        while let Some(part) = chunks.next() {
            send(
                &mut self.socket,
                Pdu::PData {
                    data: vec![PDataValue {
                        presentation_context_id: id,
                        value_type: if cmd {
                            PDataValueType::Command
                        } else {
                            PDataValueType::Data
                        },
                        is_last: chunks.peek().is_none(),
                        data: part.to_vec(),
                    }],
                },
            )?;
        }
        Ok(())
    }
    fn take(&mut self, cmd: bool) -> Result<(u8, Object)> {
        let mut bytes = vec![];
        let mut context = None;
        loop {
            if self.queue.is_empty() {
                let Pdu::PData { data } = read(&mut self.socket)? else {
                    return Err(bad("unexpected DIMSE response"));
                };
                self.queue.extend(data);
            }
            let v = self.queue.pop_front().ok_or_else(|| bad("empty PDU"))?;
            let id = v.presentation_context_id;
            if *context.get_or_insert(id) != id
                || cmd != (v.value_type == PDataValueType::Command)
                || bytes.len() + v.data.len() > if cmd { 65536 } else { 512 << 20 }
            {
                return Err(bad("invalid DIMSE fragments"));
            }
            bytes.extend(v.data);
            if v.is_last {
                let ts = if cmd { IMPLICIT } else { self.syntax(id)? };
                return Ok((
                    id,
                    Object::read_dataset_with_ts(
                        &bytes[..],
                        TransferSyntaxRegistry
                            .get(ts)
                            .ok_or_else(|| bad("unknown syntax"))?,
                    )
                    .map_err(err)?,
                ));
            }
        }
    }
    fn close(mut self) -> Result<()> {
        send(&mut self.socket, Pdu::ReleaseRQ)?;
        if !matches!(read(&mut self.socket)?, Pdu::ReleaseRP) {
            return Err(bad("release failed"));
        }
        Ok(())
    }
}
fn command(field: u16, sop: &str, instance: Option<&str>, reply: Option<u16>) -> Object {
    let mut ds = Object::new_empty();
    ds.put_str(Tag(0, 2), VR::UI, sop);
    if let Some(uid) = instance {
        ds.put_str(Tag(0, 0x1000), VR::UI, uid);
    }
    let fields = if let Some(id) = reply {
        vec![(0x120, id), (0x900, 0), (0x800, 0x101)]
    } else {
        vec![(0x110, 1), (0x700, 0), (0x800, 0)]
    };
    for (tag, n) in fields.into_iter().chain([(0x100, field)]) {
        ds.put(DataElement::new(
            Tag(0, tag),
            VR::US,
            PrimitiveValue::from(n),
        ));
    }
    Object::command_from_element_iter(ds)
}
fn number(ds: &Object, t: u16) -> Result<u16> {
    ds.element(Tag(0, t)).map_err(err)?.to_int().map_err(err)
}
fn string(ds: &Object, t: Tag) -> Result<String> {
    Ok(ds
        .element(t)
        .map_err(err)?
        .to_str()
        .map_err(err)?
        .into_owned())
}
pub(super) fn dimse(c: &Config) -> Result<Vec<Value>> {
    let mut out = vec![];
    if c.action == Action::Store {
        for path in files(c.path.as_deref().ok_or_else(|| bad("missing input"))?)? {
            let file = dicom_object::open_file(path).map_err(err)?;
            let sop = string(&file, Tag(8, 22))?;
            let uid = string(&file, Tag(8, 24))?;
            let mut link = Link::connect(c, &sop, file.meta().transfer_syntax())?;
            link.put(1, true, &command(1, &sop, Some(&uid), None))?;
            link.put(1, false, &file)?;
            let (id, r) = link.take(true)?;
            if id != 1
                || number(&r, 0x100)? != 0x8001
                || number(&r, 0x120)? != 1
                || number(&r, 0x900)? != 0
            {
                return Err(bad("store failed"));
            }
            out.push(json!({"sop":uid}));
            link.close()?;
        }
        return Ok(out);
    }
    let (sop, field) = match c.action {
        Action::Retrieve => (GET, 0x10),
        Action::Worklist => (MWL, 0x20),
        _ => (FIND, 0x20),
    };
    let mut query = Object::new_empty();
    if sop != MWL {
        query.put_str(Tag(8, 0x52), VR::CS, "STUDY");
        query.put_str(Tag(32, 13), VR::UI, c.uid.as_deref().unwrap_or(""));
    }
    if let Some(m) = c.query.as_object() {
        for (k, v) in m {
            let entry = dicom_dictionary_std::StandardDataDictionary
                .by_name(k)
                .ok_or_else(|| bad("unknown query keyword"))?;
            query.put_str(
                entry.tag(),
                entry.vr().relaxed(),
                v.as_str().ok_or_else(|| bad("expected text query"))?,
            );
        }
    }
    if sop == MWL && query.iter().next().is_none() {
        query.put_str(Tag(16, 16), VR::PN, "");
    }
    let mut link = Link::connect(c, sop, EXPLICIT)?;
    link.put(1, true, &command(field, sop, None, None))?;
    link.put(1, false, &query)?;
    loop {
        let (id, response) = link.take(true)?;
        let kind = number(&response, 0x100)?;
        if kind == 1 && sop == GET {
            let (context, ds) = link.take(false)?;
            let class = string(&ds, Tag(8, 22))?;
            let uid = string(&ds, Tag(8, 24))?;
            if context != id
                || id % 2 == 0
                || link.classes.get(id as usize / 2) != Some(&class)
                || string(&response, Tag(0, 2))? != class
                || string(&response, Tag(0, 0x1000))? != uid
                || Some(string(&ds, Tag(32, 13))?) != c.uid
            {
                return Err(bad("unexpected storage suboperation"));
            }
            let mut buf = vec![];
            ds.with_meta(FileMetaTableBuilder::new().transfer_syntax(link.syntax(id)?))
                .map_err(err)?
                .write_all(&mut buf)
                .map_err(err)?;
            write_retrieved(c, &(out.len() + 1), &buf)?;
            link.put(
                id,
                true,
                &command(0x8001, &class, Some(&uid), Some(number(&response, 0x110)?)),
            )?;
            out.push(json!({"sop":uid}));
            continue;
        }
        if id != 1 || kind != field | 0x8000 || number(&response, 0x120)? != 1 {
            return Err(bad("unexpected response"));
        }
        match number(&response, 0x900)? {
            0 => break,
            0xff00 | 0xff01 => {
                if sop != GET {
                    let (ctx, ds) = link.take(false)?;
                    if ctx != 1 {
                        return Err(bad("unexpected response context"));
                    }
                    out.push(dicom_json::to_value(&ds).map_err(err)?);
                }
            }
            status => return Err(Error::Status(format!("DIMSE {status:04x}"))),
        }
    }
    link.close()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    #[test]
    fn get_accepts_storage_suboperation_and_confirms_it() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("dimse://{}", listener.local_addr().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let Pdu::AssociationRQ(rq) = read(&mut socket).unwrap() else {
                panic!()
            };
            assert_eq!(rq.presentation_contexts[0].abstract_syntax, GET);
            let ct = "1.2.840.10008.5.1.4.1.1.2";
            let ctx = rq
                .presentation_contexts
                .iter()
                .find(|p| p.abstract_syntax == ct)
                .unwrap()
                .id;
            let accepted: Vec<_> = [1, ctx]
                .into_iter()
                .map(|id| PresentationContextResult {
                    id,
                    reason: PresentationContextResultReason::Acceptance,
                    transfer_syntax: EXPLICIT.into(),
                })
                .collect();
            send(
                &mut socket,
                Pdu::AssociationAC(AssociationAC {
                    protocol_version: 1,
                    calling_ae_title: rq.calling_ae_title,
                    called_ae_title: rq.called_ae_title,
                    application_context_name: rq.application_context_name,
                    presentation_contexts: accepted.clone(),
                    user_variables: vec![UserVariableItem::MaxLength(16384)],
                }),
            )
            .unwrap();
            let mut link = Link {
                socket,
                accepted,
                queue: VecDeque::new(),
                chunk: 32,
                classes: vec![],
            };
            assert_eq!(number(&link.take(true).unwrap().1, 0x100).unwrap(), 0x10);
            assert_eq!(
                string(&link.take(false).unwrap().1, Tag(32, 13)).unwrap(),
                "2.25.1"
            );
            let mut ds = Object::new_empty();
            ds.put_str(Tag(32, 13), VR::UI, "2.25.1");
            ds.put_str(Tag(8, 22), VR::UI, ct);
            ds.put_str(Tag(8, 24), VR::UI, "2.25.2");
            link.put(ctx, true, &command(1, ct, Some("2.25.2"), None))
                .unwrap();
            link.put(ctx, false, &ds).unwrap();
            let (id, reply) = link.take(true).unwrap();
            assert_eq!(id, ctx);
            assert_eq!(number(&reply, 0x100).unwrap(), 0x8001);
            link.put(1, true, &command(0x8010, GET, None, Some(1)))
                .unwrap();
            assert!(matches!(read(&mut link.socket).unwrap(), Pdu::ReleaseRQ));
            send(&mut link.socket, Pdu::ReleaseRP).unwrap();
        });
        let dest = tmp.path().join("received");
        let config = Config {
            endpoint,
            protocol: crate::Protocol::Dimse,
            action: Action::Retrieve,
            uid: Some("2.25.1".into()),
            path: Some(dest.clone()),
            query: Value::Null,
            calling: "TEST".into(),
            called: "MOCK".into(),
        };
        crate::run(&config).unwrap();
        peer.join().unwrap();
        let file = dicom_object::open_file(dest.join("00000001.dcm")).unwrap();
        assert_eq!(file.meta().media_storage_sop_instance_uid(), "2.25.2");
    }
}

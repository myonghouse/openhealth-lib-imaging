//! Offline OHAI v1 adapter. The processor supplies its own inference function.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;

const INVALID: &str = "Invalid OHAI packet";
const HEADER: usize = 16384;
const MAX: usize = 40 + HEADER + (64 << 20);

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    protocol: String,
    #[serde(rename = "type")]
    message: String,
    pub reference: String,
    pub dims: [usize; 3],
    pub spacing: [f64; 3],
    pub kind: String,
    pub start: usize,
    pub end: usize,
    pub position: [usize; 3],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub position: [usize; 3],
    pub diameter: f64,
    pub score: f64,
}

impl Plan {
    fn contains(&self, p: [usize; 3]) -> bool {
        p.into_iter().zip(self.dims).all(|(i, n)| i < n)
    }
    fn count(&self) -> Result<usize, &'static str> {
        let [w, h, d] = self.dims;
        if self.protocol != "openhealth.dicom.ai/1"
            || self.message != "request"
            || !matches!(self.kind.as_str(), "lung" | "liver" | "nodule")
            || self.reference.len() != 64
            || !self
                .reference
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !self.contains(self.position)
            || self.spacing.iter().any(|x| !x.is_finite() || *x <= 0.)
            || self.start > self.end
            || self.end >= d
            || w.checked_mul(h)
                .and_then(|n| n.checked_mul(d))
                .is_none_or(|n| n > 64 << 20)
        {
            return Err(INVALID);
        }
        let n = w * h * (self.end - self.start + 1);
        if n > 16 << 20 {
            return Err(INVALID);
        }
        Ok(n)
    }
}

pub struct Request {
    pub plan: Plan,
    packet: Vec<u8>,
    offset: usize,
}

impl Request {
    /// Little-endian samples in X-fastest order, restricted to the requested slab.
    pub fn hu(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.packet[self.offset..]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
    }
}

pub fn read_request(stream: impl Read) -> Result<Request, &'static str> {
    let mut packet = Vec::new();
    stream
        .take(MAX as u64 + 1)
        .read_to_end(&mut packet)
        .map_err(|_| INVALID)?;
    if !(40..=MAX).contains(&packet.len()) || &packet[..4] != b"OHAI" {
        return Err(INVALID);
    }
    let offset = 8usize
        .checked_add(u32::from_le_bytes(packet[4..8].try_into().unwrap()) as usize)
        .ok_or(INVALID)?;
    let body = packet.len() - 32;
    if offset > 8 + HEADER || offset > body || Sha256::digest(&packet[..body])[..] != packet[body..]
    {
        return Err(INVALID);
    }
    packet.truncate(body);
    let plan: Plan = serde_json::from_slice(&packet[8..offset]).map_err(|_| INVALID)?;
    if packet.len() - offset != plan.count()? * 4 {
        return Err(INVALID);
    }
    let request = Request {
        plan,
        packet,
        offset,
    };
    if request.hu().any(|v| !v.is_finite()) {
        return Err(INVALID);
    }
    Ok(request)
}

pub fn encode_result(
    plan: &Plan,
    mask: &[u8],
    candidates: &[Candidate],
) -> Result<Vec<u8>, &'static str> {
    let count = plan.count()?;
    if mask.len() != count
        || mask.iter().any(|&v| v > 1)
        || candidates.len() > 20
        || (!candidates.is_empty() && plan.kind != "nodule")
    {
        return Err(INVALID);
    }
    let [w, h, _] = plan.dims;
    for hit in candidates {
        let [x, y, z] = hit.position;
        if !plan.contains(hit.position)
            || !(plan.start..=plan.end).contains(&z)
            || mask[((z - plan.start) * h + y) * w + x] == 0
            || !hit.score.is_finite()
            || !(hit.diameter > 0. && hit.diameter <= 500.)
        {
            return Err(INVALID);
        }
    }
    let mut header = serde_json::to_value(plan).map_err(|_| INVALID)?;
    header["type"] = "result".into();
    header["candidates"] = serde_json::to_value(candidates).map_err(|_| INVALID)?;
    let header = serde_json::to_vec(&header).map_err(|_| INVALID)?;
    if header.len() > HEADER {
        return Err(INVALID);
    }
    let mut out = b"OHAI".to_vec();
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(header);
    for block in mask.chunks(8) {
        out.push(
            block
                .iter()
                .enumerate()
                .fold(0, |bits, (i, v)| bits | (v << i)),
        );
    }
    out.extend(Sha256::digest(&out));
    Ok(out)
}

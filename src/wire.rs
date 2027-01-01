//! Gameplay v1. One bounded value per packet, with numeric field IDs.
//! Values in memory never pass through a text serializer here.
use anyhow::{Result, bail, ensure};
use serde_json::Value;

mod typed;
include!("wire_fields.rs");

pub const PACKET: u8 = 5;
pub const BATCH: u8 = 6;

pub fn number(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
pub fn string(out: &mut Vec<u8>, s: &str) {
    number(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}
pub fn key(out: &mut Vec<u8>, s: &str) {
    let id = field_id(s);
    number(out, id);
    if id == 0 {
        string(out, s);
    }
}
pub fn object(out: &mut Vec<u8>, len: usize) {
    out.push(7);
    number(out, len as u64);
}
pub fn write(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Null => out.push(0),
        Value::Bool(b) => out.push(1 + u8::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_u64() {
                if i < 247 {
                    out.push(i as u8 + 9);
                } else {
                    out.push(3);
                    number(out, i);
                }
            } else if let Some(i) = n.as_i64() {
                out.push(4);
                number(out, i.unsigned_abs());
            } else {
                out.push(5);
                out.extend_from_slice(&n.as_f64().unwrap().to_le_bytes());
            }
        }
        Value::String(s) => {
            out.push(6);
            string(out, s);
        }
        Value::Object(map) => {
            object(out, map.len());
            for (k, v) in map {
                key(out, k);
                write(out, v);
            }
        }
        Value::Array(a) => {
            out.push(8);
            number(out, a.len() as u64);
            for v in a {
                write(out, v);
            }
        }
    }
}
pub(crate) fn encode_typed(value: &impl serde::Serialize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(160);
    out.push(PACKET);
    value.serialize(typed::Writer(&mut out))?;
    Ok(out)
}

pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = vec![PACKET];
    write(&mut out, v);
    out
}

/// Small typed envelopes with optional fields. Keep a single-byte field
/// count so a field can also be embedded in a second record without encoding it again.
pub(crate) struct Record(Vec<u8>);
impl Record {
    pub fn new() -> Self {
        Self::with_capacity(3)
    }
    pub fn with_capacity(capacity: usize) -> Self {
        let mut out = Vec::with_capacity(capacity);
        out.extend_from_slice(&[PACKET, 7, 0]);
        Self(out)
    }
    pub(crate) fn append_fields(&mut self, fields: &Self) {
        assert!(self.0[2] + fields.0[2] < 128);
        self.0[2] += fields.0[2];
        self.0.extend_from_slice(&fields.0[3..]);
    }
    fn start(&mut self, name: &str) {
        assert!(self.0[2] < 127);
        self.0[2] += 1;
        key(&mut self.0, name);
    }
    pub fn field(&mut self, name: &str, v: &Value) -> &[u8] {
        self.start(name);
        let start = self.0.len();
        write(&mut self.0, v);
        &self.0[start..]
    }
    pub fn typed<T: serde::Serialize + ?Sized>(&mut self, name: &str, v: &T) -> Result<&[u8]> {
        self.start(name);
        let start = self.0.len();
        v.serialize(typed::Writer(&mut self.0))?;
        Ok(&self.0[start..])
    }
    pub fn encoded(&mut self, name: &str, body: &[u8]) {
        self.start(name);
        self.0.extend_from_slice(body);
    }
    pub fn finish(self) -> Vec<u8> {
        self.0
    }
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let Some((v, tail)) = self.0.split_at_checked(n) else {
            bail!("truncated packet")
        };
        self.0 = tail;
        Ok(v)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn number(&mut self) -> Result<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            ensure!(shift < 63 || b <= 1, "integer overflow");
            n |= u64::from(b & 127) << shift;
            if b < 128 {
                ensure!(shift == 0 || b != 0, "overlong integer");
                return Ok(n);
            }
        }
        bail!("integer overflow")
    }
    fn len(&mut self) -> Result<usize> {
        let n = usize::try_from(self.number()?)?;
        ensure!(n <= self.0.len(), "truncated field");
        Ok(n)
    }
    fn string(&mut self) -> Result<String> {
        let n = self.len()?;
        Ok(std::str::from_utf8(self.take(n)?)?.to_owned())
    }
    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure!(depth <= 64, "packet nesting limit");
        Ok(match self.byte()? {
            0 => Value::Null,
            1 => false.into(),
            2 => true.into(),
            3 => {
                let n = self.number()?;
                ensure!(n >= 247, "noncanonical integer");
                n.into()
            }
            8 => {
                let n = self.len()?;
                let mut a = Vec::new();
                for _ in 0..n {
                    a.push(self.value(depth + 1)?);
                }
                Value::Array(a)
            }
            4 => {
                let n = self.number()?;
                ensure!(n > 0 && n <= 1 << 63, "negative integer overflow");
                (n as i64).wrapping_neg().into()
            }
            5 => {
                let n = f64::from_le_bytes(self.take(8)?.try_into()?);
                ensure!(n.is_finite(), "invalid float");
                n.into()
            }
            6 => self.string()?.into(),
            7 => {
                let n = self.len()?;
                let mut map = serde_json::Map::new();
                for _ in 0..n {
                    let id = usize::try_from(self.number()?)?;
                    let k = if id == 0 {
                        self.string()?
                    } else {
                        FIELDS
                            .get(id - 1)
                            .ok_or_else(|| anyhow::anyhow!("unknown field"))?
                            .to_string()
                    };
                    ensure!(
                        map.insert(k, self.value(depth + 1)?).is_none(),
                        "duplicate key"
                    );
                }
                Value::Object(map)
            }
            b => (b - 9).into(),
        })
    }
}
// Compare the fixed fields of server-generated acceptances byte for byte.
// Other packet layouts always travel in full.
pub struct Acceptance<'a> {
    revision_and_type: &'a [u8],
    at_ms: u64,
    pub request: &'a [u8],
    cursor: u64,
    pilot: u64,
    pub actions: &'a [u8],
}
impl Acceptance<'_> {
    pub fn follows_except_request(&self, prior: &Self) -> bool {
        self.cursor <= (1 << 53) - 1
            && prior.cursor.checked_add(1) == Some(self.cursor)
            && prior.pilot.checked_add(1) == Some(self.pilot)
            && self.at_ms == prior.at_ms
            && self.revision_and_type == prior.revision_and_type
            && self.actions == prior.actions
    }
}
pub fn acceptance(packet: &[u8]) -> Option<Acceptance<'_>> {
    fn integer(r: &mut Reader<'_>, key: &str) -> Option<u64> {
        if r.number().ok()? != field_id(key) {
            return None;
        }
        match r.byte().ok()? {
            3 => r.number().ok(),
            n @ 9.. => Some(u64::from(n - 9)),
            _ => None,
        }
    }
    fn string(r: &mut Reader<'_>, key: &str) -> Option<()> {
        if r.number().ok()? != field_id(key) || r.byte().ok()? != 6 {
            return None;
        }
        let len = r.len().ok()?;
        r.take(len).ok()?;
        Some(())
    }
    let mut r = Reader(packet);
    if r.take(3).ok()? != [PACKET, 7, 8] {
        return None;
    }
    integer(&mut r, "revision")?;
    integer(&mut r, "first_id")?;
    string(&mut r, "type")?;
    let revision_and_type = &packet[..packet.len() - r.0.len()];
    let cursor = integer(&mut r, "cursor")?;
    let at_ms = integer(&mut r, "at_ms")?;
    let start = r.0;
    string(&mut r, "request_id")?;
    // Keep the encoded string, excluding its field key.
    let mut field = Reader(&start[..start.len() - r.0.len()]);
    field.number().ok()?;
    let request = field.0;
    let pilot = integer(&mut r, "pilot")?;
    if r.number().ok()? != field_id("actions") || r.0.first() != Some(&8) {
        return None;
    }
    Some(Acceptance {
        revision_and_type,
        at_ms,
        request,
        cursor,
        pilot,
        actions: r.0,
    })
}

pub fn decode(bytes: &[u8]) -> Result<Value> {
    let mut r = Reader(bytes);
    ensure!(r.byte()? == PACKET, "expected binary gameplay v1");
    let value = r.value(0)?;
    ensure!(r.0.is_empty(), "trailing packet bytes");
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vectors() {
        let v = serde_json::json!({"pilot":[null,true,false,0,247,248,u64::MAX,i64::MIN,1.25,"é"]});
        let b = encode(&v);
        assert_eq!(decode(&b).unwrap(), v);
        for i in 0..b.len() {
            assert!(decode(&b[..i]).is_err());
        }
        for bad in [
            &[5, 7, 2, 1, 0, 1, 0][..],
            &[5, 3, 128, 0],
            &[5, 6, 1, 255],
            &[5, 0, 0],
            &[5, 7, 255, 127],
        ] {
            assert!(decode(bad).is_err())
        }
        assert!(decode(&[vec![5], [8, 1].repeat(100), vec![0]].concat()).is_err());
        for (i, k) in FIELDS.iter().enumerate() {
            assert_eq!(field_id(k), i as u64 + 1);
        }
    }
}

//! Reads preset files the person already owns from the original synth (".SerumPreset") and
//! turns them into WaveCraft patches at run time. Nothing from those files is shipped with
//! the app; the person points WaveCraft at their own folder.
//!
//! File layout: "XferJson\0", u64 length + JSON header (name, author, tags), then
//! u32 uncompressed size, u32 format number and a Zstandard frame holding CBOR data.
use serde_json::Value;
use std::path::Path;

pub struct RawPreset {
    pub header: Value,
    pub data: Value,
}

pub fn read_raw(path: &Path) -> Result<RawPreset, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() < 17 || &bytes[..9] != b"XferJson\0" {
        return Err("not a preset file".into());
    }
    let hlen = u64::from_le_bytes(bytes[9..17].try_into().unwrap()) as usize;
    let hend = 17 + hlen;
    if bytes.len() < hend + 8 {
        return Err("file is cut short".into());
    }
    let header: Value = serde_json::from_slice(&bytes[17..hend]).map_err(|e| e.to_string())?;
    let body = &bytes[hend + 8..];
    let mut dec = ruzstd::decoding::StreamingDecoder::new(body).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    std::io::Read::read_to_end(&mut dec, &mut raw).map_err(|e| e.to_string())?;
    let cb: ciborium::Value = ciborium::de::from_reader(&raw[..]).map_err(|e| e.to_string())?;
    Ok(RawPreset { header, data: cbor_to_json(cb) })
}

fn cbor_to_json(v: ciborium::Value) -> Value {
    use ciborium::Value as C;
    match v {
        C::Integer(i) => {
            let n: i128 = i.into();
            Value::from(n as i64)
        }
        C::Float(f) => serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null),
        C::Text(s) => Value::String(s),
        C::Bool(b) => Value::Bool(b),
        C::Null => Value::Null,
        C::Bytes(b) => Value::String(format!("<{} bytes>", b.len())),
        C::Array(a) => Value::Array(a.into_iter().map(cbor_to_json).collect()),
        C::Map(m) => {
            let mut o = serde_json::Map::new();
            for (k, v) in m {
                let k = match k {
                    C::Text(s) => s,
                    other => format!("{:?}", other),
                };
                o.insert(k, cbor_to_json(v));
            }
            Value::Object(o)
        }
        C::Tag(_, b) => cbor_to_json(*b),
        _ => Value::Null,
    }
}

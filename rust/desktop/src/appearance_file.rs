//! A successfully written appearance file must also be acceptable to the loader.
//! Apply one byte budget to the full, pretty-printed UTF-8 document plus newline.
use serde_json::Value;
use std::io::{self, Read, Write};

pub(super) const LIMIT: usize = 1_048_576;

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "桌面外观设置文件超过 1 MiB")
}

pub(super) fn decode(source: impl Read) -> io::Result<Value> {
    let mut bytes = Vec::new();
    source.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(too_large());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

struct Bounded(Vec<u8>);

impl Write for Bounded {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        if chunk.len() > LIMIT - self.0.len() {
            return Err(too_large());
        }
        self.0.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn encode(value: &Value) -> io::Result<Vec<u8>> {
    let mut out = Bounded(Vec::new());
    serde_json::to_writer_pretty(&mut out, value)?;
    out.write_all(b"\n")?;
    Ok(out.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_budget_round_trips_with_unknown_fields_but_one_more_byte_cannot_be_saved() {
        let mut value = json!({"theme":"Sky", "future":{"label":"雪雪","blob":""}});
        let remaining = LIMIT - encode(&value).unwrap().len();
        value["future"]["blob"] = Value::String("x".repeat(remaining));
        let persisted = encode(&value).unwrap();
        assert_eq!(persisted.len(), LIMIT);
        assert_eq!(decode(persisted.as_slice()).unwrap(), value);
        value["theme"] = json!("Astro"); // a valid setting, but this document now exceeds the cap
        assert!(encode(&value).is_err());
        assert_eq!(decode(persisted.as_slice()).unwrap()["theme"], "Sky");
    }

    #[test]
    fn oversized_input_stops_reading_after_a_single_excess_byte() {
        let source = vec![b' '; LIMIT + 2048];
        let mut cursor = io::Cursor::new(&source);
        assert_eq!(decode(&mut cursor).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(cursor.position(), (LIMIT + 1) as u64);
    }
}

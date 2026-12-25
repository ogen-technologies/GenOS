use super::{Error, MESSAGE_BYTES, Result};
use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};
use base64ct::{Base64, Encoding};
use core::fmt::Write;
use gen_studio::{Value, value::NUMBER_SCALE};
use zeroize::Zeroizing;

pub fn encode(value: &Value) -> Result<Zeroizing<Vec<u8>>> {
    value.validate().map_err(|_| Error::Capacity)?;
    fn emit(v: &Value, out: &mut String) -> Result<()> {
        match v {
            Value::Null => out.push_str("null"),
            Value::Boolean(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Integer(n) => write!(out, "{n}").map_err(|_| Error::Capacity)?,
            Value::Decimal(n) => {
                let magnitude = n.unsigned_abs();
                if *n < 0 {
                    out.push('-');
                }
                write!(
                    out,
                    "{}.{:06}",
                    magnitude / NUMBER_SCALE as u64,
                    magnitude % NUMBER_SCALE as u64
                )
                .map_err(|_| Error::Capacity)?;
            }
            Value::Text(s) => out.push_str(&Zeroizing::new(
                serde_json::to_string(s).map_err(|_| Error::Invalid)?,
            )),
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    emit(v, out)?;
                }
                out.push(']');
            }
            Value::Object(a) => {
                out.push('{');
                for (i, (k, v)) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Zeroizing::new(
                        serde_json::to_string(k).map_err(|_| Error::Invalid)?,
                    ));
                    out.push(':');
                    emit(v, out)?;
                }
                out.push('}');
            }
        }
        if out.len() > MESSAGE_BYTES {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    let mut out = Zeroizing::new(String::new());
    emit(value, &mut out)?;
    Ok(Zeroizing::new(out.as_bytes().to_vec()))
}
pub fn decode(bytes: &[u8], json: bool) -> Result<Value> {
    if bytes.len() > MESSAGE_BYTES {
        return Err(Error::Capacity);
    }
    let value = if json {
        // Bound node/depth growth before serde allocates its owned tree. Strings
        // and escaped punctuation cannot increase structural counters.
        let (mut quoted, mut escaped, mut depth, mut nodes, mut token) =
            (false, false, 0usize, 0usize, false);
        for b in bytes.iter().copied() {
            if quoted {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    quoted = false;
                }
                continue;
            }
            match b {
                b'"' => {
                    quoted = true;
                    nodes += 1;
                    token = false;
                }
                b'[' | b'{' => {
                    depth += 1;
                    nodes += 1;
                    token = false;
                }
                b']' | b'}' => {
                    depth = depth.checked_sub(1).ok_or(Error::Protocol)?;
                    token = false;
                }
                b',' | b':' => token = false,
                b if b.is_ascii_whitespace() => token = false,
                _ => {
                    if !token {
                        nodes += 1;
                        token = true;
                    }
                }
            }
            if depth > gen_studio::value::VALUE_DEPTH || nodes > gen_studio::value::VALUE_ITEMS * 2
            {
                return Err(Error::Capacity);
            }
        }
        fn from(v: serde_json::Value) -> Result<Value> {
            Ok(match v {
                serde_json::Value::Null => Value::Null,
                serde_json::Value::Bool(b) => Value::Boolean(b),
                serde_json::Value::String(s) => Value::Text(s),
                serde_json::Value::Number(n) => {
                    if let Some(n) = n.as_i64() {
                        Value::Integer(n)
                    } else {
                        Value::Decimal(decimal(&Zeroizing::new(n.to_string()))?)
                    }
                }
                serde_json::Value::Array(a) => {
                    Value::Array(a.into_iter().map(from).collect::<Result<_>>()?)
                }
                serde_json::Value::Object(a) => Value::Object(
                    a.into_iter()
                        .map(|(k, v)| Ok((k, from(v)?)))
                        .collect::<Result<_>>()?,
                ),
            })
        }
        from(serde_json::from_slice(bytes).map_err(|_| Error::Protocol)?)?
    } else if let Ok(text) = core::str::from_utf8(bytes) {
        Value::Text(text.into())
    } else {
        Value::Object(vec![
            ("encoding".into(), Value::Text("base64".into())),
            ("data".into(), Value::Text(Base64::encode_string(bytes))),
        ])
    };
    value.validate().map_err(|_| Error::Capacity)?;
    Ok(value)
}
fn decimal(s: &str) -> Result<i64> {
    let (mantissa, exp) = s.split_once(['e', 'E']).map_or(Ok((s, 0i32)), |(m, e)| {
        Ok((m, e.parse().map_err(|_| Error::Invalid)?))
    })?;
    let negative = mantissa.starts_with('-');
    let digits = mantissa.trim_start_matches('-');
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
        || !(-24..=24).contains(&exp)
    {
        return Err(Error::Invalid);
    }
    let mut n = 0i128;
    for b in whole.bytes().chain(frac.bytes()) {
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(i128::from(b - b'0')))
            .ok_or(Error::Capacity)?;
    }
    let shift = 6 + exp - i32::try_from(frac.len()).map_err(|_| Error::Capacity)?;
    if shift >= 0 {
        n = n
            .checked_mul(10i128.checked_pow(shift as u32).ok_or(Error::Capacity)?)
            .ok_or(Error::Capacity)?;
    } else {
        let divisor = 10i128
            .checked_pow(shift.unsigned_abs())
            .ok_or(Error::Invalid)?;
        if n % divisor != 0 {
            return Err(Error::Invalid);
        }
        n /= divisor;
    }
    if negative {
        n = -n;
    }
    i64::try_from(n).map_err(|_| Error::Capacity)
}

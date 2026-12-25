use alloc::vec::Vec;
use gen_studio::Value;
use gen_studio::{Error, Result};
use rmodbus::client::ModbusRequest;
use zeroize::{Zeroize, Zeroizing};

/// One exact TCP request and its bound acknowledgement. Never reused after an
/// uncertain write. Protocol limits are narrower than the codec's storage.
pub struct ModbusClient {
    request: ModbusRequest,
    wire: Vec<u8>,
    function: u8,
}
impl ModbusClient {
    pub fn new(
        transaction: u16,
        unit: u8,
        function: u8,
        address: u16,
        count: u16,
        input: &Value,
    ) -> Result<Self> {
        let limit = match function {
            1 | 2 => 2000,
            3 | 4 => 125,
            5 | 6 => 1,
            15 => 1968,
            16 => 123,
            _ => return Err(Error::Unsupported),
        };
        if unit == 0
            || unit > 247
            || count == 0
            || count > limit
            || u32::from(address) + u32::from(count) > 65536
        {
            return Err(Error::Invalid);
        }
        let mut request = ModbusRequest::new_tcp_udp(unit, transaction);
        let mut wire = Vec::new();
        wire.try_reserve_exact(260).map_err(|_| Error::Capacity)?;
        let generated = match function {
            1..=4 => {
                if input != &Value::Null {
                    return Err(Error::Type);
                }
                match function {
                    1 => request.generate_get_coils(address, count, &mut wire),
                    2 => request.generate_get_discretes(address, count, &mut wire),
                    3 => request.generate_get_holdings(address, count, &mut wire),
                    _ => request.generate_get_inputs(address, count, &mut wire),
                }
            }
            5 => request.generate_set_coil(
                address,
                match input {
                    Value::Boolean(v) => *v,
                    _ => return Err(Error::Type),
                },
                &mut wire,
            ),
            6 => request.generate_set_holding(address, register(input)?, &mut wire),
            15 => {
                let Value::Array(values) = input else {
                    return Err(Error::Type);
                };
                if values.len() != usize::from(count) {
                    return Err(Error::Type);
                }
                let values = Zeroizing::new(
                    values
                        .iter()
                        .map(|v| match v {
                            Value::Boolean(b) => Ok(u8::from(*b)),
                            _ => Err(Error::Type),
                        })
                        .collect::<Result<Vec<u8>>>()?,
                );
                request.generate_set_coils_bulk(address, values.as_slice(), &mut wire)
            }
            16 => {
                let Value::Array(values) = input else {
                    return Err(Error::Type);
                };
                if values.len() != usize::from(count) {
                    return Err(Error::Type);
                }
                let mut values: Vec<u16> = values.iter().map(register).collect::<Result<_>>()?;
                let result = request.generate_set_holdings_bulk(address, &values, &mut wire);
                values.zeroize();
                result
            }
            _ => return Err(Error::Unsupported),
        };
        generated.map_err(|_| Error::Invalid)?;
        if wire.len() > 260 {
            return Err(Error::Capacity);
        }
        Ok(Self {
            request,
            wire,
            function,
        })
    }
    pub fn wire(&self) -> &[u8] {
        &self.wire
    }
    pub fn mutation(&self) -> bool {
        self.function > 4
    }
    /// None means an incomplete header/frame, not a successful request.
    pub fn frame_length(&self, bytes: &[u8]) -> Result<Option<usize>> {
        if bytes.len() < 6 {
            return Ok(None);
        }
        let length = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
        if !(3..=254).contains(&length)
            || bytes[..2] != self.request.tr_id.to_be_bytes()
            || bytes[2..4] != [0, 0]
        {
            return Err(Error::Invalid);
        }
        Ok(Some(length + 6))
    }
    pub fn response(&self, bytes: &[u8]) -> Result<Value> {
        if self.frame_length(bytes)? != Some(bytes.len())
            || bytes.get(6) != Some(&self.request.unit_id)
        {
            return Err(Error::Invalid);
        }
        if bytes[7] == self.function | 0x80 {
            if bytes.len() != 9 {
                return Err(Error::Invalid);
            }
            return Err(Error::Denied);
        }
        if bytes[7] != self.function {
            return Err(Error::Invalid);
        }
        if self.mutation() {
            if bytes.len() != 12 || bytes[8..10] != self.wire[8..10] {
                return Err(Error::Invalid);
            }
            let expected = if self.function == 5 || self.function == 6 {
                &self.wire[10..12]
            } else {
                &self.request.count.to_be_bytes()
            };
            if &bytes[10..12] != expected {
                return Err(Error::Invalid);
            }
            self.request.parse_ok(bytes).map_err(|_| Error::Invalid)?;
            return Ok(Value::Boolean(true));
        }
        let count = usize::from(self.request.count);
        let expected = if self.function <= 2 {
            count.div_ceil(8)
        } else {
            count * 2
        };
        if bytes.len() != expected + 9 || usize::from(bytes[8]) != expected {
            return Err(Error::Invalid);
        }
        if self.function <= 2 {
            if !count.is_multiple_of(8) && bytes[bytes.len() - 1] >> (count % 8) != 0 {
                return Err(Error::Invalid);
            }
            let mut values = Vec::<bool>::new();
            self.request
                .parse_bool(bytes, &mut values)
                .map_err(|_| Error::Invalid)?;
            if values.len() != count {
                return Err(Error::Invalid);
            }
            Ok(Value::Array(
                values.into_iter().map(Value::Boolean).collect(),
            ))
        } else {
            let mut values = Vec::<u16>::new();
            self.request
                .parse_u16(bytes, &mut values)
                .map_err(|_| Error::Invalid)?;
            if values.len() != count {
                return Err(Error::Invalid);
            }
            Ok(Value::Array(
                values
                    .into_iter()
                    .map(|v| Value::Integer(i64::from(v)))
                    .collect(),
            ))
        }
    }
}
impl Drop for ModbusClient {
    fn drop(&mut self) {
        self.wire.zeroize();
    }
}
fn register(value: &Value) -> Result<u16> {
    match value {
        Value::Integer(v) => u16::try_from(*v).map_err(|_| Error::Type),
        _ => Err(Error::Type),
    }
}
pub fn modbus_read(
    transaction: u16,
    unit: u8,
    function: u8,
    address: u16,
    count: u16,
) -> Result<[u8; 12]> {
    let limit = match function {
        1 | 2 => 2000,
        3 | 4 => 125,
        _ => return Err(Error::Unsupported),
    };
    if unit == 0
        || unit > 247
        || count == 0
        || count > limit
        || u32::from(address) + u32::from(count) > 65536
    {
        return Err(Error::Invalid);
    }
    let [a, b] = transaction.to_be_bytes();
    let [c, d] = address.to_be_bytes();
    let [e, f] = count.to_be_bytes();
    Ok([a, b, 0, 0, 0, 6, unit, function, c, d, e, f])
}
pub fn modbus_response(bytes: &[u8], transaction: u16, unit: u8, function: u8) -> Result<&[u8]> {
    if bytes.len() < 9
        || bytes.len() > 260
        || bytes[..2] != transaction.to_be_bytes()
        || bytes[2..4] != [0, 0]
        || usize::from(u16::from_be_bytes([bytes[4], bytes[5]])) + 6 != bytes.len()
        || bytes[6] != unit
    {
        return Err(Error::Invalid);
    }
    if bytes[7] == function | 0x80 {
        return Err(Error::Denied);
    }
    if bytes[7] != function || usize::from(bytes[8]) + 9 != bytes.len() {
        return Err(Error::Invalid);
    }
    Ok(&bytes[9..])
}

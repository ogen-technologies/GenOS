use gen_project_runtime::protocol::Frames;
use gen_studio::{Error, Framing};
#[test]
fn framing_is_fragment_safe_backpressured_and_rejects_oversized_headers() {
    for little_endian in [false, true] {
        let mut frames = Frames::new(Framing::LengthPrefixed {
            bytes: 2,
            little_endian,
        })
        .unwrap();
        let header = if little_endian {
            3u16.to_le_bytes()
        } else {
            3u16.to_be_bytes()
        };
        frames.push(&header[..1]).unwrap();
        assert_eq!(frames.peek().unwrap(), None);
        frames.push(&header[1..]).unwrap();
        frames.push(b"ab").unwrap();
        assert_eq!(frames.peek().unwrap(), None);
        frames.push(b"c").unwrap();
        assert_eq!(frames.peek().unwrap(), Some(b"abc".as_slice()));
        assert_eq!(frames.peek().unwrap(), Some(b"abc".as_slice()));
        frames.consume().unwrap();
        assert_eq!(frames.buffered(), 0);
    }
    let mut lines = Frames::new(Framing::Delimited(b'\n')).unwrap();
    lines.push(b"first\nsecond\n").unwrap();
    assert_eq!(lines.peek().unwrap(), Some(b"first".as_slice()));
    lines.consume().unwrap();
    assert_eq!(lines.peek().unwrap(), Some(b"second".as_slice()));
    lines.consume().unwrap();
    assert_eq!(lines.buffered(), 0);
    assert!(Frames::new(Framing::Fixed(65535)).is_err());
    let mut frames = Frames::new(Framing::LengthPrefixed {
        bytes: 4,
        little_endian: false,
    })
    .unwrap();
    frames.push(&u32::MAX.to_be_bytes()).unwrap();
    assert_eq!(frames.peek(), Err(Error::Capacity));
}
#[test]
fn modbus_all_supported_functions_bind_transaction_unit_shape_and_write_echo() {
    use gen_project_runtime::protocol::modbus::ModbusClient;
    use gen_studio::Value;
    for function in [1, 2, 3, 4, 5, 6, 15, 16] {
        let count = if function == 5 || function == 6 { 1 } else { 2 };
        let input = match function {
            1..=4 => Value::Null,
            5 => Value::Boolean(true),
            6 => Value::Integer(42),
            15 => Value::Array(vec![Value::Boolean(true), Value::Boolean(false)]),
            _ => Value::Array(vec![Value::Integer(42), Value::Integer(43)]),
        };
        let codec = ModbusClient::new(0x1020, 7, function, 12, count, &input).unwrap();
        let mut reply = if function <= 2 {
            vec![0x10, 0x20, 0, 0, 0, 4, 7, function, 1, 1]
        } else if function <= 4 {
            vec![0x10, 0x20, 0, 0, 0, 7, 7, function, 4, 0, 42, 0, 43]
        } else {
            codec.wire()[..12].to_vec()
        };
        let length = (reply.len() - 6) as u16;
        reply[4..6].copy_from_slice(&length.to_be_bytes());
        let value = codec.response(&reply).unwrap();
        assert_eq!(
            value,
            if function <= 2 {
                Value::Array(vec![Value::Boolean(true), Value::Boolean(false)])
            } else if function <= 4 {
                Value::Array(vec![Value::Integer(42), Value::Integer(43)])
            } else {
                Value::Boolean(true)
            }
        );
        for index in [0, 3, 6, 7, 8] {
            let mut tampered = reply.clone();
            tampered[index] ^= 1;
            assert!(
                codec.response(&tampered).is_err(),
                "FC{function} byte{index}"
            );
        }
        if function > 4 {
            let mut tampered = reply.clone();
            tampered[11] ^= 1;
            assert!(codec.response(&tampered).is_err());
        }
    }
}
#[test]
fn modbus_limits_exceptions_truncation_and_coil_padding_are_strict() {
    use gen_project_runtime::protocol::modbus::ModbusClient;
    use gen_studio::Value;
    assert!(ModbusClient::new(1, 1, 1, 0, 2000, &Value::Null).is_ok());
    assert!(ModbusClient::new(1, 1, 1, 0, 2001, &Value::Null).is_err());
    assert!(ModbusClient::new(1, 1, 3, 65535, 2, &Value::Null).is_err());
    assert!(
        ModbusClient::new(
            1,
            1,
            16,
            0,
            124,
            &Value::Array(vec![Value::Integer(1); 124])
        )
        .is_err()
    );
    assert!(
        ModbusClient::new(
            1,
            1,
            15,
            0,
            1969,
            &Value::Array(vec![Value::Boolean(true); 1969])
        )
        .is_err()
    );
    let client = ModbusClient::new(1, 1, 1, 0, 1, &Value::Null).unwrap();
    let good = [0, 1, 0, 0, 0, 4, 1, 1, 1, 1];
    for n in 0..good.len() {
        assert!(client.response(&good[..n]).is_err());
    }
    assert!(client.response(&[0, 1, 0, 0, 0, 4, 1, 1, 1, 0x81]).is_err());
    assert_eq!(
        client.response(&[0, 1, 0, 0, 0, 3, 1, 0x81, 2]),
        Err(Error::Denied)
    );
}

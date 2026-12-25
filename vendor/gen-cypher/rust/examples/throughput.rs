use std::{hint::black_box, time::Instant};

use gen_cypher::{GenCypher, SymmetricOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let payload_length = arguments
        .next()
        .map_or(Ok(4096usize), |value| value.parse())?;
    let iterations = arguments.next().map_or(Ok(5usize), |value| value.parse())?;
    let subkey_count = arguments.next().map_or(Ok(0usize), |value| value.parse())?;
    let trials = arguments.next().map_or(Ok(3usize), |value| value.parse())?;
    if payload_length > GenCypher::MAX_INPUT_LEN || iterations == 0 || trials == 0 {
        return Err("payload must fit the API limit; iterations/trials must be non-zero".into());
    }
    if subkey_count > 2 {
        return Err("this comparison fixture supports zero, one, or two subkeys".into());
    }

    let master = sequence(1, 64);
    let available_subkeys = [sequence(101, 32), sequence(151, 64)];
    let subkey_refs = available_subkeys[..subkey_count]
        .iter()
        .map(Vec::as_slice)
        .collect::<Vec<_>>();
    let plaintext: Vec<u8> = (0..payload_length)
        .map(|index| index.wrapping_mul(73).to_le_bytes()[0])
        .collect();
    let cipher = GenCypher::new(&master, &subkey_refs, SymmetricOptions::default())?;

    for _ in 0..2 {
        let warmup = cipher.encode(&plaintext, Some(b"benchmark"))?;
        assert_eq!(cipher.decode(&warmup, Some(b"benchmark"))?, plaintext);
    }

    let mut encode_seconds = Vec::with_capacity(trials);
    let mut decode_seconds = Vec::with_capacity(trials);
    let mut last_length = 0usize;
    for _ in 0..trials {
        let mut envelopes = Vec::with_capacity(iterations);
        let encode_start = Instant::now();
        for _ in 0..iterations {
            envelopes.push(cipher.encode(black_box(&plaintext), Some(b"benchmark"))?);
        }
        encode_seconds.push(encode_start.elapsed().as_secs_f64());
        last_length = envelopes.last().map_or(0, Vec::len);

        let decode_start = Instant::now();
        for envelope in &envelopes {
            let decoded = cipher.decode(black_box(envelope), Some(b"benchmark"))?;
            assert_eq!(decoded, plaintext);
        }
        decode_seconds.push(decode_start.elapsed().as_secs_f64());
    }

    let encode_seconds = median(&mut encode_seconds);
    let decode_seconds = median(&mut decode_seconds);
    let iteration_count = f64::from(u32::try_from(iterations)?);
    let mebibytes = f64::from(u32::try_from(payload_length)?) * iteration_count / (1024.0 * 1024.0);
    println!(
        "runtime=rust payload={payload_length} subkeys={subkey_count} envelope={last_length} \
         iterations={iterations} trials={trials} encode_ms_op={:.3} decode_ms_op={:.3} \
         encode_mib_s={:.3} decode_mib_s={:.3}",
        encode_seconds * 1000.0 / iteration_count,
        decode_seconds * 1000.0 / iteration_count,
        mebibytes / encode_seconds,
        mebibytes / decode_seconds
    );
    Ok(())
}

fn sequence(start: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| start.wrapping_add(index.to_le_bytes()[0]))
        .collect()
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len() % 2 == 0 {
        values[middle - 1] / 2.0 + values[middle] / 2.0
    } else {
        values[middle]
    }
}

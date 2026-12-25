//! Canonical EFI boot payload: preserve every loaded byte and load attribute.
//! Debugging keeps the complete original ELF. This transformation removes only
//! non-loaded trailing data and section-table metadata outside all PT_LOADs.
#![forbid(unsafe_code)]

pub const ORIGINAL_LIMIT: usize = 64 * 1024 * 1024;
pub const PAYLOAD_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Load {
    pub index: usize,
    pub flags: u32,
    pub offset: u64,
    pub virtual_address: u64,
    pub physical_address: u64,
    pub file_bytes: u64,
    pub memory_bytes: u64,
    pub alignment: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Layout {
    pub entry: u64,
    pub loads: Vec<Load>,
    table_end: usize,
}

fn word(image: &[u8], at: usize, bytes: usize) -> Result<u64, &'static str> {
    let value = image
        .get(at..at.checked_add(bytes).ok_or("ELF field overflow")?)
        .ok_or("truncated ELF field")?;
    Ok(value
        .iter()
        .enumerate()
        .fold(0, |n, (i, b)| n | u64::from(*b) << (i * 8)))
}

pub fn layout(image: &[u8]) -> Result<Layout, &'static str> {
    if image.len() > ORIGINAL_LIMIT
        || image.get(..7) != Some(b"\x7fELF\x02\x01\x01")
        || word(image, 16, 2)? != 2
        || word(image, 18, 2)? != 62
        || word(image, 20, 4)? != 1
        || word(image, 52, 2)? != 64
        || word(image, 54, 2)? != 56
    {
        return Err("bounded static x86-64 ELF required");
    }
    let entry = word(image, 24, 8)?;
    let phoff = usize::try_from(word(image, 32, 8)?).map_err(|_| "ELF table offset")?;
    let count = word(image, 56, 2)? as usize;
    let table_end = phoff.checked_add(count * 56).ok_or("ELF table overflow")?;
    if phoff < 64 || !(1..=16).contains(&count) || table_end > image.len() {
        return Err("ELF program-table extent");
    }
    let mut loads: Vec<Load> = Vec::with_capacity(count);
    for index in 0..count {
        let at = phoff + index * 56;
        let kind = word(image, at, 4)?;
        if kind != 1 {
            if !matches!(kind, 0 | 0x6474_e551) || word(image, at + 32, 8)? != 0 {
                return Err("unsupported non-load program segment");
            }
            continue;
        }
        let load = Load {
            index,
            flags: word(image, at + 4, 4)? as u32,
            offset: word(image, at + 8, 8)?,
            virtual_address: word(image, at + 16, 8)?,
            physical_address: word(image, at + 24, 8)?,
            file_bytes: word(image, at + 32, 8)?,
            memory_bytes: word(image, at + 40, 8)?,
            alignment: word(image, at + 48, 8)?,
        };
        let end = load
            .virtual_address
            .checked_add(load.memory_bytes)
            .ok_or("ELF load overflow")?;
        if !matches!(load.flags, 4..=6)
            || load.virtual_address != load.physical_address
            || load.virtual_address == 0
            || end > 1 << 32
            || load.memory_bytes == 0
            || load.file_bytes > load.memory_bytes
            || load
                .offset
                .checked_add(load.file_bytes)
                .is_none_or(|n| n > image.len() as u64)
            || load.alignment < 4096
            || !load.alignment.is_power_of_two()
            || !load.virtual_address.is_multiple_of(4096)
            || load.virtual_address % load.alignment != load.offset % load.alignment
            || loads.iter().any(|p| {
                load.virtual_address < p.virtual_address + p.memory_bytes && p.virtual_address < end
            })
        {
            return Err("ELF load bounds, alignment, ownership or W^X");
        }
        loads.push(load);
    }
    if !loads.iter().any(|p| {
        p.flags == 5 && p.virtual_address <= entry && entry < p.virtual_address + p.file_bytes
    }) {
        return Err("entry outside file-backed RX segment");
    }
    let shoff = word(image, 40, 8)?;
    let shsize = word(image, 58, 2)?;
    let shcount = word(image, 60, 2)?;
    let names = word(image, 62, 2)?;
    if shoff == 0 {
        if shcount != 0 || names != 0 || !matches!(shsize, 0 | 64) {
            return Err("invalid absent section table");
        }
    } else if shsize != 64
        || !(1..=4096).contains(&shcount)
        || names >= shcount
        || shoff
            .checked_add(shcount * shsize)
            .is_none_or(|n| n > image.len() as u64)
    {
        return Err("invalid original section table");
    }
    Ok(Layout {
        entry,
        loads,
        table_end,
    })
}

pub fn boot_payload(original: &[u8]) -> Result<Vec<u8>, &'static str> {
    let parsed = layout(original)?;
    for load in &parsed.loads {
        for (start, end) in [(40, 48), (58, 64)] {
            if load.offset < end && start < load.offset + load.file_bytes {
                return Err("section metadata itself belongs to a load segment");
            }
        }
    }
    let end = parsed
        .loads
        .iter()
        .map(|p| (p.offset + p.file_bytes) as usize)
        .max()
        .unwrap_or(64)
        .max(parsed.table_end);
    if end > PAYLOAD_LIMIT {
        return Err("loaded payload exceeds unchanged 32 MiB envelope");
    }
    let mut payload = original[..end].to_vec();
    payload[40..48].fill(0);
    payload[58..64].fill(0);
    verify_loads(original, &payload)?;
    Ok(payload)
}

pub fn verify_loads(original: &[u8], payload: &[u8]) -> Result<Layout, &'static str> {
    let before = layout(original)?;
    let after = layout(payload)?;
    if before.entry != after.entry || before.loads != after.loads {
        return Err("loaded attributes or entry changed during packaging");
    }
    for segment in &before.loads {
        let begin = segment.offset as usize;
        let end = begin + segment.file_bytes as usize;
        if original[begin..end] != payload[begin..end] {
            return Err("loaded bytes changed during packaging");
        }
    }
    Ok(after)
}

pub fn verify_payload(original: &[u8], payload: &[u8]) -> Result<Layout, &'static str> {
    let parsed = verify_loads(original, payload)?;
    if payload != boot_payload(original)? {
        return Err("noncanonical boot payload");
    }
    Ok(parsed)
}

pub fn contract(original: &[u8], payload: &[u8]) -> Result<serde_json::Value, &'static str> {
    use sha2::{Digest, Sha256};
    let parsed = verify_payload(original, payload)?;
    let file = |bytes: &[u8]| serde_json::json!({"bytes":bytes.len(),"sha256":format!("{:x}",Sha256::digest(bytes))});
    let loads: Vec<_> = parsed.loads.iter().map(|p| {
        let bytes = &payload[p.offset as usize..(p.offset+p.file_bytes)as usize];
        serde_json::json!({"index":p.index,"flags":p.flags,"offset":p.offset,"virtual_address":p.virtual_address,"physical_address":p.physical_address,"file_bytes":p.file_bytes,"memory_bytes":p.memory_bytes,"alignment":p.alignment,"sha256":format!("{:x}",Sha256::digest(bytes))})
    }).collect();
    Ok(
        serde_json::json!({"schema":1,"kind":"ogen.pc.boot-payload","transformation":"nonloaded-tail-and-section-metadata-v1","original":file(original),"payload":file(payload),"entry":parsed.entry,"loads":loads}),
    )
}

pub fn contract_bytes(original: &[u8], payload: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut bytes =
        serde_json::to_vec(&contract(original, payload)?).map_err(|_| "payload JSON")?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn verify_contract(
    original: &[u8],
    payload: &[u8],
    supplied: &[u8],
) -> Result<(), &'static str> {
    if supplied.len() > 16384 || supplied != contract_bytes(original, payload)? {
        return Err("boot payload attestation differs from exact original/load bytes");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(data: &mut [u8], at: usize, value: u64, bytes: usize) {
        data[at..at + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
    }
    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 16384];
        data[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (at, value, bytes) in [
            (16, 2, 2),
            (18, 62, 2),
            (20, 1, 4),
            (24, 0x2000000, 8),
            (32, 64, 8),
            (40, 16000, 8),
            (52, 64, 2),
            (54, 56, 2),
            (56, 3, 2),
            (58, 64, 2),
            (60, 2, 2),
            (62, 1, 2),
        ] {
            put(&mut data, at, value, bytes);
        }
        for i in 0..3 {
            let at = 64 + i * 56;
            let offset = (i + 1) * 4096;
            let address = 0x2000000 + i * 4096;
            for (relative, value, bytes) in [
                (0, 1, 4),
                (4, [5, 4, 6][i], 4),
                (8, offset as u64, 8),
                (16, address as u64, 8),
                (24, address as u64, 8),
                (32, 32, 8),
                (40, 4096, 8),
                (48, 4096, 8),
            ] {
                put(&mut data, at + relative, value, bytes);
            }
            data[offset..offset + 32].fill(i as u8 + 1);
        }
        data
    }
    #[test]
    fn all_load_attributes_and_bytes_remain_identical() {
        let original = fixture();
        let payload = boot_payload(&original).unwrap();
        assert_eq!(payload.len(), 12320);
        assert!(payload.len() < original.len());
        let result = verify_payload(&original, &payload).unwrap();
        assert_eq!(result.loads.len(), 3);
        assert_eq!(word(&payload, 40, 8).unwrap(), 0);
        assert_eq!(word(&payload, 60, 2).unwrap(), 0);
    }
    #[test]
    fn debug_size_does_not_expand_the_boot_envelope() {
        let mut original = fixture();
        original.resize(33 * 1024 * 1024 + 1, 42);
        assert_eq!(boot_payload(&original).unwrap().len(), 12320);
    }
    #[test]
    fn loaded_byte_metadata_and_entry_corruption_are_refused() {
        let original = fixture();
        let payload = boot_payload(&original).unwrap();
        for at in [24, 68, 72, 80, 88, 96, 104, 112, 4096, 8192, 12288] {
            let mut changed = payload.clone();
            changed[at] ^= 1;
            assert!(verify_payload(&original, &changed).is_err(), "offset {at}");
        }
        let mut changed = payload.clone();
        changed.push(0);
        assert!(verify_payload(&original, &changed).is_err());
    }
    #[test]
    fn the_attestation_binds_original_debug_bytes_as_well_as_loaded_bytes() {
        let original = fixture();
        let payload = boot_payload(&original).unwrap();
        let report = contract_bytes(&original, &payload).unwrap();
        verify_contract(&original, &payload, &report).unwrap();
        let mut changed = original.clone();
        changed[15000] ^= 1;
        assert!(verify_contract(&changed, &payload, &report).is_err());
        let mut wrong = report.clone();
        wrong[1] ^= 1;
        assert!(verify_contract(&original, &payload, &wrong).is_err());
        assert!(verify_contract(&original, &payload, &report[..report.len() - 1]).is_err());
    }
    #[test]
    fn header_loaded_by_the_kernel_cannot_be_rewritten() {
        let mut original = fixture();
        put(&mut original, 72, 0, 8);
        put(&mut original, 96, 4096, 8);
        assert!(boot_payload(&original).is_err());
    }
    #[test]
    fn malformed_and_truncated_files_fail_closed() {
        let original = fixture();
        for end in [0, 6, 63, 64, 128, 4096, 16127] {
            assert!(boot_payload(&original[..end]).is_err());
        }
        for (at, value, bytes) in [
            (18, 183, 2),
            (32, u64::MAX, 8),
            (56, 64, 2),
            (68, 7, 4),
            (96, 8192, 8),
            (40, u64::MAX, 8),
        ] {
            let mut changed = original.clone();
            put(&mut changed, at, value, bytes);
            assert!(boot_payload(&changed).is_err());
        }
    }
}

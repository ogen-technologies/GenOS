use ogen_device_lab_agent::storage::{Crc32, Error, Header, Table, protective_mbr};

const CAPACITY: u64 = 4096;
fn seal(header: &mut [u8; 512]) {
    header[16..20].fill(0);
    let crc = Crc32::digest(&header[..92]);
    header[16..20].copy_from_slice(&crc.to_le_bytes());
}
fn header(array: &[u8], count: u32, backup: bool) -> [u8; 512] {
    let mut h = [0; 512];
    h[..8].copy_from_slice(b"EFI PART");
    for (at, value) in [
        (8, 0x10000u32),
        (12, 92),
        (80, count),
        (84, 128),
        (88, Crc32::digest(array)),
    ] {
        h[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in [
        (24, if backup { CAPACITY - 1 } else { 1 }),
        (32, if backup { 1 } else { CAPACITY - 1 }),
        (40, 34),
        (48, CAPACITY - 34),
        (
            72,
            if backup {
                CAPACITY - 1 - (array.len() as u64).div_ceil(512)
            } else {
                2
            },
        ),
    ] {
        h[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    h[56] = 1;
    seal(&mut h);
    h
}
fn entries(count: usize) -> Vec<u8> {
    let mut bytes = vec![0; count * 128];
    for (i, (first, last)) in [(64u64, 127u64), (128, 255)]
        .into_iter()
        .enumerate()
        .take(count)
    {
        let e = &mut bytes[i * 128..(i + 1) * 128];
        e[0] = 1;
        e[16] = i as u8 + 1;
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
    }
    bytes
}
fn table(data: &[u8], h: Header) -> Result<u16, Error> {
    let mut table = Table::new(h);
    assert_eq!(table.finish(), Err(Error::Incomplete));
    for bytes in data.chunks(512) {
        let mut block = [0xaa; 512];
        block[..bytes.len()].copy_from_slice(bytes);
        table.push(&block)?;
    }
    let summary = table.finish()?;
    assert_eq!(summary.crc32, Crc32::digest(data));
    Ok(summary.used)
}

#[test]
fn ieee_crc_streaming_matches_published_check_vector() {
    assert_eq!(Crc32::digest(b"123456789"), 0xcbf43926);
    let mut crc = Crc32::default();
    crc.update(b"123");
    crc.update(b"456789");
    assert_eq!(crc.value(), 0xcbf43926);
}

#[test]
fn primary_backup_and_partial_last_sector_are_validated_without_padding_crc() {
    for count in [5, 128] {
        let bytes = entries(count);
        let p = Header::parse(&header(&bytes, count as u32, false), CAPACITY, 1).unwrap();
        let b = Header::parse(&header(&bytes, count as u32, true), CAPACITY, CAPACITY - 1).unwrap();
        assert!(p.matches_mirror(&b));
        assert_eq!(table(&bytes, p), Ok(2));
        assert_eq!(table(&bytes, b), Ok(2));
        let mut changed = header(&bytes, count as u32, true);
        changed[56] ^= 2;
        seal(&mut changed);
        assert!(!p.matches_mirror(&Header::parse(&changed, CAPACITY, CAPACITY - 1).unwrap()));
    }
}

#[test]
fn header_checksum_addresses_reservations_and_unbounded_counts_fail_closed() {
    let bytes = entries(128);
    let good = header(&bytes, 128, false);
    let mut bad = good;
    bad[16] ^= 1;
    assert_eq!(Header::parse(&bad, CAPACITY, 1), Err(Error::HeaderCrc));
    for (at, value) in [
        (24, 2u64),
        (32, CAPACITY),
        (40, 2),
        (48, CAPACITY),
        (72, u64::MAX),
    ] {
        let mut bad = good;
        bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
        seal(&mut bad);
        assert_eq!(Header::parse(&bad, CAPACITY, 1), Err(Error::Bounds));
    }
    for (at, value) in [(80, 0u32), (80, u32::MAX), (84, 1024), (84, 129)] {
        let mut bad = good;
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        seal(&mut bad);
        assert_eq!(Header::parse(&bad, CAPACITY, 1), Err(Error::Unsupported));
    }
    assert!(Header::parse(&good, CAPACITY, 0).is_err());
}

#[test]
fn overlap_duplicate_guid_out_of_range_and_array_corruption_are_distinct() {
    for (change, expected) in [
        (0, Error::Overlap),
        (1, Error::DuplicateGuid),
        (2, Error::Entry),
    ] {
        let mut bytes = entries(128);
        match change {
            0 => bytes[128 + 32..128 + 40].copy_from_slice(&100u64.to_le_bytes()),
            1 => bytes[128 + 16] = 1,
            _ => bytes[32..40].copy_from_slice(&2u64.to_le_bytes()),
        }
        let h = Header::parse(&header(&bytes, 128, false), CAPACITY, 1).unwrap();
        assert_eq!(table(&bytes, h), Err(expected));
        let mut state = Table::new(h);
        assert_eq!(state.push(bytes[..512].try_into().unwrap()), Err(expected));
        assert_eq!(state.push(&[0; 512]), Err(Error::Failed));
    }
    let mut bytes = entries(128);
    let h = Header::parse(&header(&bytes, 128, false), CAPACITY, 1).unwrap();
    bytes[56] ^= 1;
    assert_eq!(table(&bytes, h), Err(Error::EntriesCrc));
}

#[test]
fn protective_mbr_refuses_hybrid_or_wrong_capacity_layouts() {
    let mut bytes = [0; 512];
    bytes[510..].copy_from_slice(&[0x55, 0xaa]);
    bytes[450] = 0xee;
    bytes[454..458].copy_from_slice(&1u32.to_le_bytes());
    bytes[458..462].copy_from_slice(&((CAPACITY - 1) as u32).to_le_bytes());
    assert!(protective_mbr(&bytes, CAPACITY));
    assert!(!protective_mbr(&bytes, CAPACITY + 1));
    bytes[466] = 0x83;
    assert!(!protective_mbr(&bytes, CAPACITY));
}

fn captured_disk() -> std::collections::BTreeMap<u64, [u8; 512]> {
    let bytes = entries(128);
    let mut disk = std::collections::BTreeMap::new();
    let mut mbr = [0; 512];
    mbr[510..].copy_from_slice(&[0x55, 0xaa]);
    mbr[450] = 0xee;
    mbr[454..458].copy_from_slice(&1u32.to_le_bytes());
    mbr[458..462].copy_from_slice(&((CAPACITY - 1) as u32).to_le_bytes());
    disk.insert(0, mbr);
    disk.insert(1, header(&bytes, 128, false));
    disk.insert(CAPACITY - 1, header(&bytes, 128, true));
    for (index, block) in bytes.chunks_exact(512).enumerate() {
        disk.insert(2 + index as u64, block.try_into().unwrap());
        disk.insert(CAPACITY - 33 + index as u64, block.try_into().unwrap());
    }
    disk
}

#[test]
fn grouped_verifier_reads_both_whole_tables_and_stops_on_first_io_or_format_error() {
    use ogen_device_lab_agent::storage::{Event, LayoutError, verify_layout};
    let disk = captured_disk();
    let mut calls = Vec::new();
    let mut events = Vec::new();
    verify_layout(
        CAPACITY,
        |lba, out| {
            calls.push(lba);
            *out = disk[&lba];
            Ok::<(), u16>(())
        },
        |e| events.push(e),
    )
    .unwrap();
    assert_eq!(calls.len(), 67);
    assert_eq!(calls[..3], [0, 1, CAPACITY - 1]);
    assert_eq!(events.last(), Some(&Event::Stage(6)));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Table { summary, .. } if summary.used == 2))
            .count(),
        2
    );
    for scenario in 0..3 {
        let mut disk = disk.clone();
        let mut calls = Vec::new();
        if scenario == 1 {
            let h = disk.get_mut(&(CAPACITY - 1)).unwrap();
            h[56] ^= 2;
            seal(h);
        }
        if scenario == 2 {
            disk.get_mut(&2).unwrap()[56] ^= 1;
        }
        let result = verify_layout(
            CAPACITY,
            |lba, out| {
                calls.push(lba);
                if scenario == 0 && calls.len() == 6 {
                    return Err(42u16);
                }
                *out = disk[&lba];
                Ok(())
            },
            |_| {},
        );
        match scenario {
            0 => {
                assert_eq!(result, Err(LayoutError::Read(42)));
                assert_eq!(calls.len(), 6);
            }
            1 => {
                assert_eq!(result, Err(LayoutError::Format(Error::Mirror)));
                assert_eq!(calls.len(), 3);
            }
            _ => {
                assert_eq!(result, Err(LayoutError::Format(Error::EntriesCrc)));
                assert_eq!(calls.len(), 35);
            }
        }
    }
}

#[test]
fn missing_disk_guid_is_an_explicit_read_only_board_policy() {
    use ogen_device_lab_agent::storage::{
        DiskIdentity, LayoutError, verify_layout, verify_layout_with_identity,
    };
    let mut disk = captured_disk();
    for lba in [1, CAPACITY - 1] {
        let h = disk.get_mut(&lba).unwrap();
        h[56..72].fill(0);
        seal(h);
    }
    assert_eq!(
        verify_layout(
            CAPACITY,
            |lba, out| {
                *out = disk[&lba];
                Ok::<(), ()>(())
            },
            |_| {}
        ),
        Err(LayoutError::Format(Error::Unsupported))
    );
    verify_layout_with_identity(
        CAPACITY,
        DiskIdentity::ObserveMissingGuid,
        |lba, out| {
            *out = disk[&lba];
            Ok::<(), ()>(())
        },
        |_| {},
    )
    .unwrap();
    disk.get_mut(&2).unwrap()[128 + 16] = 1; // Duplicate partition identity is never allowed by the policy.
    assert_eq!(
        verify_layout_with_identity(
            CAPACITY,
            DiskIdentity::ObserveMissingGuid,
            |lba, out| {
                *out = disk[&lba];
                Ok::<(), ()>(())
            },
            |_| {}
        ),
        Err(LayoutError::Format(Error::DuplicateGuid))
    );
}

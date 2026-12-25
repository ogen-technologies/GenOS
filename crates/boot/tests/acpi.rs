use gen_boot::{
    Error,
    acpi::{Topology, discover},
};

fn fix_sum(data: &mut [u8], at: usize) {
    data[at] = 0;
    data[at] = 0u8.wrapping_sub(data.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
}
fn table(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut data = vec![0; 36];
    data[..4].copy_from_slice(tag);
    data.extend_from_slice(body);
    let len = data.len() as u32;
    data[4..8].copy_from_slice(&len.to_le_bytes());
    fix_sum(&mut data, 9);
    data
}
fn survey(mut tables: Vec<Vec<u8>>, edit: impl FnOnce(&mut [Vec<u8>])) -> Result<Topology, Error> {
    let mut rsdp = vec![0; 36];
    rsdp[..8].copy_from_slice(b"RSD PTR ");
    rsdp[15] = 2;
    rsdp[20] = 36;
    rsdp[24..32].copy_from_slice(&2u64.to_le_bytes());
    fix_sum(&mut rsdp[..20], 8);
    fix_sum(&mut rsdp, 32);
    let pointers = (3..3 + tables.len() as u64)
        .flat_map(u64::to_le_bytes)
        .collect::<Vec<_>>();
    tables.splice(..0, [rsdp, table(b"XSDT", &pointers)]);
    edit(&mut tables);
    discover(1, |addr, len| {
        tables
            .get(addr.checked_sub(1).ok_or(Error::Invalid)? as usize)
            .and_then(|v| v.get(..len))
            .ok_or(Error::Missing)
    })
}
#[test]
fn discovers_acpi_paths_and_only_enabled_processors() {
    let mut apic = vec![0; 8];
    apic.extend([
        0, 8, 0, 0, 1, 0, 0, 0, 0, 8, 1, 1, 0, 0, 0, 0, 1, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    apic[28..32].copy_from_slice(&0xfec0_0000u32.to_le_bytes());
    apic.extend([5, 12, 0, 0]);
    apic.extend(0xfee0_0000u64.to_le_bytes());
    apic.extend([9, 16, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    let mut mcfg = vec![0; 24];
    mcfg[8..16].copy_from_slice(&0xe000_0000u64.to_le_bytes());
    mcfg[19] = 255;
    let mut dmar = vec![0; 12];
    dmar.extend([0, 0, 16, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        survey(
            vec![
                table(b"APIC", &apic),
                table(b"MCFG", &mcfg),
                table(b"DMAR", &dmar)
            ],
            |_| {}
        ),
        Ok(Topology {
            cpus: 2,
            io_apics: 1,
            local_apic_address: 0xfee0_0000,
            gsi_zero_io_apic: Some(0xfec0_0000),
            ecam: 1,
            iommu: 1
        })
    );
}
#[test]
fn rejects_stale_checksums_bad_lengths_dangling_and_duplicate_pointers() {
    for which in 0..3 {
        assert!(
            survey(vec![table(b"APIC", &[0; 8])], |tables| tables[which][9] ^=
                1)
            .is_err()
        );
    }
    assert!(survey(vec![table(b"APIC", &[0; 10])], |_| {}).is_err());
    assert!(survey(vec![table(b"MCFG", &[0; 24])], |_| {}).is_err());
    assert!(survey(vec![table(b"DMAR", &[0; 16])], |_| {}).is_err());
    assert!(
        survey(vec![table(b"APIC", &[0; 8])], |t| {
            t[1][36] = 99;
            fix_sum(&mut t[1], 9)
        })
        .is_err()
    );
    assert!(
        survey(vec![table(b"APIC", &[0; 8]); 2], |t| {
            t[1][44] = 3;
            fix_sum(&mut t[1], 9)
        })
        .is_err()
    );
    assert!(survey(vec![table(b"APIC", &[0; 8]); 2], |_| {}).is_err());
}

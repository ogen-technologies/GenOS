//! Read-only verifier. Inputs never select commands, signing keys or devices.
#![forbid(unsafe_code)]
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "verification input unavailable")?;
    let meta = file.metadata().map_err(|_| "input metadata")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit as u64 {
        return Err("verification requires a bounded regular file".into());
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "input read")?;
    if data.len() as u64 != meta.len() {
        return Err("verification input changed".into());
    }
    Ok(data)
}

fn word(data: &[u8], offset: usize, count: usize) -> Result<u64, String> {
    let bytes = data
        .get(offset..offset.checked_add(count).ok_or("offset overflow")?)
        .ok_or("truncated executable")?;
    Ok(bytes
        .iter()
        .enumerate()
        .fold(0, |n, (shift, byte)| n | u64::from(*byte) << (shift * 8)))
}

fn pe(data: &[u8]) -> Result<(), String> {
    if data.get(..2) != Some(b"MZ") {
        return Err("expected PE32+ EFI application".into());
    }
    let start = usize::try_from(word(data, 0x3c, 4)?).map_err(|_| "PE offset")?;
    if !(64..=1024 * 1024).contains(&start) || data.get(start..start + 4) != Some(b"PE\0\0") {
        return Err("invalid PE header".into());
    }
    let sections = word(data, start + 6, 2)? as usize;
    let optional = word(data, start + 20, 2)? as usize;
    if word(data, start + 4, 2)? != 0x8664
        || !(1..=32).contains(&sections)
        || !(240..=512).contains(&optional)
        || word(data, start + 24, 2)? != 0x20b
        || word(data, start + 24 + 68, 2)? != 10
        || word(data, start + 22, 2)? & 2 == 0
        || word(data, start + 22, 2)? & 0x2000 != 0
    {
        return Err("PE architecture/subsystem differs from x86-64 EFI application".into());
    }
    let headers = word(data, start + 24 + 60, 4)? as usize;
    let image = word(data, start + 24 + 56, 4)?;
    let entry = word(data, start + 24 + 16, 4)?;
    let table = start + 24 + optional;
    if headers < table + sections * 40 || headers > data.len() || image > 64 * 1024 * 1024 {
        return Err("PE image/header bounds".into());
    }
    let mut ranges = Vec::with_capacity(sections);
    let mut virtual_ranges = Vec::with_capacity(sections);
    let mut executable_entry = false;
    for i in 0..sections {
        let at = table + i * 40;
        let virtual_bytes = word(data, at + 8, 4)?;
        let address = word(data, at + 12, 4)?;
        let bytes = word(data, at + 16, 4)? as usize;
        let offset = word(data, at + 20, 4)? as usize;
        let flags = word(data, at + 36, 4)?;
        if flags & 0xa0000000 == 0xa0000000
            || address.checked_add(virtual_bytes).is_none_or(|v| v > image)
            || virtual_ranges
                .iter()
                .any(|&(a, b)| address < b && a < address + virtual_bytes)
            || (bytes != 0
                && (offset < headers
                    || offset.checked_add(bytes).is_none_or(|v| v > data.len())
                    || ranges
                        .iter()
                        .any(|&(a, b)| offset < b && a < offset + bytes)))
        {
            return Err("PE section bounds or writable executable section".into());
        }
        if bytes != 0 {
            ranges.push((offset, offset + bytes));
        }
        if virtual_bytes != 0 {
            virtual_ranges.push((address, address + virtual_bytes));
        }
        executable_entry |= flags & 0x20000000 != 0
            && address <= entry
            && entry < address + virtual_bytes.min(bytes as u64);
    }
    if !executable_entry {
        return Err("PE entry outside executable section".into());
    }
    // Bound Authenticode work before handing this public file to sbverify.
    let directories = word(data, start + 24 + 108, 4)?;
    if directories > 16 {
        return Err("PE directory count".into());
    }
    if directories >= 5 {
        let certificate = word(data, start + 24 + 144, 4)? as usize;
        let bytes = word(data, start + 24 + 148, 4)? as usize;
        if certificate != 0 || bytes != 0 {
            let last = ranges.iter().map(|(_, end)| *end).max().unwrap_or(headers);
            if !certificate.is_multiple_of(8)
                || certificate < last
                || !(8..=65536).contains(&bytes)
                || certificate
                    .checked_add(bytes)
                    .is_none_or(|end| end > data.len())
            {
                return Err("PE certificate extent".into());
            }
            let end = certificate + bytes;
            let mut at = certificate;
            let mut count = 0;
            while at < end {
                count += 1;
                let length = word(data, at, 4)? as usize;
                if count > 8
                    || length < 8
                    || word(data, at + 4, 2)? != 0x200
                    || word(data, at + 6, 2)? != 2
                    || at.checked_add(length).is_none_or(|v| v > end)
                {
                    return Err("PE certificate record".into());
                }
                at = at
                    .checked_add((length + 7) & !7)
                    .ok_or("certificate overflow")?;
            }
            if at != end {
                return Err("PE certificate padding".into());
            }
        }
    }
    Ok(())
}

fn elf(data: &[u8], start: u64, end: u64) -> Result<(), String> {
    if start == 0
        || start >= end
        || end > 1u64 << 32
        || !start.is_multiple_of(4096)
        || !end.is_multiple_of(4096)
        || data.get(..7) != Some(b"\x7fELF\x02\x01\x01")
        || word(data, 16, 2)? != 2
        || word(data, 18, 2)? != 62
        || word(data, 54, 2)? != 56
    {
        return Err("ELF architecture or caller-selected load window".into());
    }
    let entry = word(data, 24, 8)?;
    let offset = usize::try_from(word(data, 32, 8)?).map_err(|_| "ELF table offset")?;
    let count = word(data, 56, 2)? as usize;
    if !(1..=16).contains(&count)
        || offset
            .checked_add(count * 56)
            .is_none_or(|n| n > data.len())
    {
        return Err("ELF table bounds".into());
    }
    let mut ranges = Vec::with_capacity(count);
    let mut executable_entry = false;
    for index in 0..count {
        let at = offset + index * 56;
        if word(data, at, 4)? != 1 {
            continue;
        }
        let flags = word(data, at + 4, 4)?;
        let file = word(data, at + 8, 8)?;
        let address = word(data, at + 16, 8)?;
        let physical = word(data, at + 24, 8)?;
        let bytes = word(data, at + 32, 8)?;
        let memory = word(data, at + 40, 8)?;
        let alignment = word(data, at + 48, 8)?;
        if memory == 0 {
            continue;
        }
        let last = address.checked_add(memory).ok_or("ELF segment overflow")?;
        if !matches!(flags, 4..=6)
            || address != physical
            || address < start
            || last > end
            || bytes > memory
            || file
                .checked_add(bytes)
                .is_none_or(|n| n > data.len() as u64)
            || alignment < 4096
            || !alignment.is_power_of_two()
            || !address.is_multiple_of(4096)
            || ranges.iter().any(|&(a, b)| address < b && a < last)
        {
            return Err("ELF segment ownership, W^X, alignment or extent".into());
        }
        executable_entry |= flags == 5 && address <= entry && entry < address + bytes;
        ranges.push((address, last));
    }
    if !executable_entry {
        return Err("ELF entry outside file-backed RX".into());
    }
    Ok(())
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return false;
    }
    let prefix = needle.len().min(16);
    let mut candidates = 0;
    for (offset, value) in data.windows(prefix).enumerate() {
        if value == &needle[..prefix] {
            candidates += 1;
            if candidates > 32 {
                return false;
            }
            if data.get(offset..offset.saturating_add(needle.len())) == Some(needle) {
                return true;
            }
        }
    }
    false
}

fn run(args: &[std::ffi::OsString]) -> Result<(), String> {
    if args.len() == 4 && args[0] == "compare" {
        let original = read(Path::new(&args[1]), gen_pc_image::ORIGINAL_LIMIT)?;
        let payload = read(Path::new(&args[2]), gen_pc_image::PAYLOAD_LIMIT)?;
        let contract = read(Path::new(&args[3]), 16384)?;
        gen_pc_image::verify_contract(&original, &payload, &contract).map_err(str::to_owned)?;
        return Ok(());
    }
    let v2 = args.len() == 9 && args[0] == "verify-payload";
    if !v2 && (args.len() != 7 || args[0] != "verify") {
        return Err(
            "Usage: gen-pc-bundle verify EFI KERNEL PUBLIC SIGNATURE START END; verify-payload EFI ORIGINAL PAYLOAD CONTRACT PUBLIC SIGNATURE START END; compare ORIGINAL PAYLOAD CONTRACT".into(),
        );
    }
    let loader = read(Path::new(&args[1]), 32 * 1024 * 1024)?;
    let original = read(Path::new(&args[2]), 64 * 1024 * 1024)?;
    let payload = if v2 {
        read(Path::new(&args[3]), 32 * 1024 * 1024)?
    } else {
        Vec::new()
    };
    if v2 {
        let contract = read(Path::new(&args[4]), 16384)?;
        gen_pc_image::verify_contract(&original, &payload, &contract).map_err(str::to_owned)?;
    }
    let kernel = if v2 {
        payload.as_slice()
    } else {
        original.as_slice()
    };
    let shift = if v2 { 2 } else { 0 };
    let public = read(Path::new(&args[3 + shift]), 1952)?;
    let signature = read(Path::new(&args[4 + shift]), 3309)?;
    pe(&loader)?;
    let number = |value: &std::ffi::OsStr| -> Result<u64, String> {
        let text = value.to_str().ok_or("load window encoding")?;
        if let Some(hex) = text.strip_prefix("0x") {
            u64::from_str_radix(hex, 16)
        } else {
            text.parse()
        }
        .map_err(|_| "load window integer".into())
    };
    elf(
        &original,
        number(&args[5 + shift])?,
        number(&args[6 + shift])?,
    )?;
    elf(kernel, number(&args[5 + shift])?, number(&args[6 + shift])?)?;
    if public.len() != 1952
        || signature.len() != 3309
        || !gen_crypto::Vault::verify(
            &public,
            &gen_boot::uefi::transcript(kernel.len() as u64, gen_crypto::digest(kernel)),
            gen_boot::uefi::SIGNING_CONTEXT,
            &signature,
        )
        .unwrap_or(false)
        || !contains(&loader, kernel)
        || !contains(&loader, &public)
        || !contains(&loader, &signature)
    {
        return Err("kernel signature or EFI embedded input binding rejected".into());
    }
    println!(
        "{{\"schema\":1,\"kind\":\"ogen.pc.bundle-verification\",\"kernel_verified\":true,\"efi_inputs_bound\":true,\"physical_installation_admitted\":false}}"
    );
    Ok(())
}

fn main() {
    if let Err(reason) = run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        eprintln!("{reason}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(data: &mut [u8], at: usize, value: u32, bytes: usize) {
        data[at..at + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
    }

    fn image() -> Vec<u8> {
        let mut data = vec![0; 1024];
        data[..2].copy_from_slice(b"MZ");
        put(&mut data, 0x3c, 64, 4);
        data[64..68].copy_from_slice(b"PE\0\0");
        for (at, value, bytes) in [
            (68, 0x8664, 2),
            (70, 1, 2),
            (84, 240, 2),
            (86, 2, 2),
            (88, 0x20b, 2),
            (104, 0x1000, 4),
            (144, 0x2000, 4),
            (148, 512, 4),
            (156, 10, 2),
            (336, 128, 4),
            (340, 0x1000, 4),
            (344, 512, 4),
            (348, 512, 4),
            (364, 0x60000020, 4),
        ] {
            put(&mut data, at, value, bytes);
        }
        data
    }

    #[test]
    fn bounded_efi_x64_application_is_accepted() {
        pe(&image()).unwrap();
    }

    #[test]
    fn wrong_machine_subsystem_or_writable_executable_image_is_refused() {
        for (at, value, bytes) in [(68, 0xaa64, 2), (156, 3, 2), (364, 0xe0000020, 4)] {
            let mut data = image();
            put(&mut data, at, value, bytes);
            assert!(pe(&data).is_err());
        }
    }

    #[test]
    fn truncated_tables_and_payloads_never_pass() {
        for cut in [0, 1, 63, 64, 256, 511, 800] {
            assert!(pe(&image()[..cut]).is_err());
        }
        let mut data = image();
        put(&mut data, 0x3c, u32::MAX, 4);
        assert!(pe(&data).is_err());
        assert!(word(&data, usize::MAX, 8).is_err());
    }

    #[test]
    fn entry_and_overlapping_file_sections_are_refused() {
        let mut data = image();
        put(&mut data, 104, 0x1800, 4);
        assert!(pe(&data).is_err());
        let mut data = image();
        put(&mut data, 70, 2, 2);
        let section = data[328..368].to_vec();
        data[368..408].copy_from_slice(&section);
        assert!(pe(&data).is_err());
    }

    #[test]
    fn virtual_overlap_and_entry_in_unbacked_section_tail_are_refused() {
        let mut data = image();
        put(&mut data, 336, 1024, 4);
        put(&mut data, 104, 0x1300, 4);
        assert!(pe(&data).is_err());
        let mut data = image();
        data.resize(1536, 0);
        put(&mut data, 70, 2, 2);
        let section = data[328..368].to_vec();
        data[368..408].copy_from_slice(&section);
        put(&mut data, 388, 1024, 4);
        assert!(pe(&data).is_err());
        put(&mut data, 380, 0x1800, 4);
        pe(&data).unwrap();
    }

    #[test]
    fn embedding_search_is_exact_and_candidate_bounded() {
        assert!(!contains(b"anything", b""));
        assert!(contains(b"prefix exact bytes suffix", b"exact bytes"));
        assert!(!contains(
            b"prefix exact bytes suffix",
            b"exact bytes wrong"
        ));
        let mut repeated = vec![7; 100];
        repeated.push(8);
        let mut needle = vec![7; 16];
        needle.push(8);
        assert!(!contains(&repeated, &needle));
    }

    #[test]
    fn authenticode_records_have_closed_extent_and_count_bounds() {
        let mut data = image();
        data.resize(1024 + 16, 0);
        put(&mut data, 196, 16, 4);
        put(&mut data, 232, 1024, 4);
        put(&mut data, 236, 16, 4);
        put(&mut data, 1024, 12, 4);
        put(&mut data, 1028, 0x200, 2);
        put(&mut data, 1030, 2, 2);
        pe(&data).unwrap();
        for (at, value) in [(232, 512), (236, 65537), (1024, u32::MAX)] {
            let mut invalid = data.clone();
            put(&mut invalid, at, value, 4);
            assert!(pe(&invalid).is_err());
        }
    }

    fn kernel() -> Vec<u8> {
        let mut data = vec![0; 512];
        data[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        put(&mut data, 16, 2, 2);
        put(&mut data, 18, 62, 2);
        put(&mut data, 24, 0x100000, 4);
        put(&mut data, 32, 64, 4);
        put(&mut data, 54, 56, 2);
        put(&mut data, 56, 1, 2);
        put(&mut data, 64, 1, 4);
        put(&mut data, 68, 5, 4);
        put(&mut data, 80, 0x100000, 4);
        put(&mut data, 88, 0x100000, 4);
        put(&mut data, 96, 512, 4);
        put(&mut data, 104, 4096, 4);
        put(&mut data, 112, 4096, 4);
        data
    }

    #[test]
    fn elf_uses_the_caller_window_and_refuses_isa_wx_or_file_mismatch() {
        elf(&kernel(), 0x100000, 0x200000).unwrap();
        assert!(elf(&kernel(), 0x200000, 0x300000).is_err());
        for (at, value, bytes) in [
            (18, 183, 2),
            (68, 7, 4),
            (96, 513, 4),
            (88, 0x110000, 4),
            (112, 6144, 4),
        ] {
            let mut data = kernel();
            put(&mut data, at, value, bytes);
            assert!(elf(&data, 0x100000, 0x200000).is_err());
        }
    }

    #[test]
    fn elf_unbacked_entry_truncated_table_and_overlapping_loads_fail() {
        let mut data = kernel();
        put(&mut data, 24, 0x100800, 4);
        assert!(elf(&data, 0x100000, 0x200000).is_err());
        let mut data = kernel();
        put(&mut data, 32, 500, 4);
        assert!(elf(&data, 0x100000, 0x200000).is_err());
        let mut data = kernel();
        put(&mut data, 56, 2, 2);
        let segment = data[64..120].to_vec();
        data[120..176].copy_from_slice(&segment);
        assert!(elf(&data, 0x100000, 0x200000).is_err());
        let mut data = kernel();
        data.resize(64 + 17 * 56, 0);
        put(&mut data, 56, 17, 2);
        assert!(elf(&data, 0x100000, 0x200000).is_err());
    }
}

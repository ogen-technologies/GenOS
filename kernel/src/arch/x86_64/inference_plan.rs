//! Pure x86 page-table cost and VA-to-owned-RAM policy. Physical starts are
//! supplied exclusively by the validated BSP, never by capsule syscalls.
use gen_inference::{IMAGE_BYTES, PRIVATE_BYTES, STACK_BYTES, capsule};
pub const BASELINE_TABLES: usize = 512;
pub const TABLE_COUNT: usize = 4096;
pub const EXTRA_TABLES: usize = TABLE_COUNT - BASELINE_TABLES;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rule {
    pub address: u64,
    pub physical: u64,
    pub bytes: u64,
    pub user: bool,
    pub executable: bool,
    pub readonly: bool,
}
impl Rule {
    pub fn allows(
        self,
        va: u64,
        pa: u64,
        bytes: u64,
        user: bool,
        write: bool,
        execute: bool,
    ) -> bool {
        let Some(end) = va.checked_add(bytes) else {
            return false;
        };
        self.user == user
            && bytes != 0
            && va >= self.address
            && end <= self.address + self.bytes
            && self.physical.checked_add(va - self.address) == Some(pa)
            && (!write || !self.readonly)
            && (!execute || self.executable)
            && !(write && execute)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub rules: [Rule; 7],
}
impl Plan {
    pub fn new(
        image: (u64, u64),
        private: (u64, u64),
        model: (u64, u64),
        file_bytes: u64,
    ) -> Result<Self, &'static str> {
        if image.1 != 36 * 1024 * 1024
            || private.1 != PRIVATE_BYTES
            || file_bytes == 0
            || file_bytes > gen_inference::MODEL_BYTES
            || !file_bytes.is_multiple_of(4096)
            || model.1 < file_bytes
            || model.1 > gen_inference::MODEL_BYTES
        {
            return Err("inference memory capacities");
        }
        let ranges = [image, private, model];
        for (i, &(start, bytes)) in ranges.iter().enumerate() {
            let end = start.checked_add(bytes).ok_or("physical range overflow")?;
            if start < 1u64 << 32
                || end >= 1u64 << 47
                || !start.is_multiple_of(4096)
                || !bytes.is_multiple_of(4096)
                || capsule::overlaps_virtual(start, bytes)
                || ranges[..i]
                    .iter()
                    .any(|&(old, n)| start < old + n && old < end)
            {
                return Err("inference physical/virtual alias");
            }
        }
        let backing = |address, bytes| Rule {
            address,
            physical: address,
            bytes,
            user: false,
            executable: false,
            readonly: false,
        };
        Ok(Self {
            rules: [
                backing(image.0, image.1),
                backing(private.0, private.1),
                backing(model.0, file_bytes),
                Rule {
                    address: capsule::BASE,
                    physical: image.0,
                    bytes: IMAGE_BYTES,
                    user: true,
                    executable: true,
                    readonly: false,
                },
                Rule {
                    address: capsule::STACK,
                    physical: image.0 + IMAGE_BYTES + 4096,
                    bytes: STACK_BYTES,
                    user: true,
                    executable: false,
                    readonly: false,
                },
                Rule {
                    address: capsule::PRIVATE,
                    physical: private.0,
                    bytes: PRIVATE_BYTES,
                    user: true,
                    executable: false,
                    readonly: false,
                },
                Rule {
                    address: capsule::MODEL,
                    physical: model.0,
                    bytes: file_bytes,
                    user: true,
                    executable: false,
                    readonly: true,
                },
            ],
        })
    }
    /// Conservative additions: no sharing of PT/PD/PDPT is assumed. The baseline
    /// already includes all supervisor identity/GOP/PCI tables, up to512.
    pub fn additional_tables(
        self,
        legacy_start: u64,
        legacy_bytes: u64,
    ) -> Result<usize, &'static str> {
        let mut count = 0usize;
        for r in self.rules {
            count = count
                .checked_add(table_bound(r.address, r.bytes)?)
                .ok_or("table cost overflow")?;
        }
        // Retained legacy EL0 image, gap and guarded stack; same ISA hierarchy.
        count = count
            .checked_add(table_bound(legacy_start, legacy_bytes)?)
            .ok_or("table cost overflow")?;
        Ok(count)
    }
}
pub fn table_bound(start: u64, bytes: u64) -> Result<usize, &'static str> {
    let end = start.checked_add(bytes).ok_or("table interval overflow")?;
    if bytes == 0 || end > 1u64 << 47 {
        return Err("table interval canonical bound");
    }
    [21, 30, 39].into_iter().try_fold(0usize, |sum, shift| {
        sum.checked_add((((end - 1) >> shift) - (start >> shift) + 1) as usize)
            .ok_or("table cost overflow")
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_worst_case_fits_reserved_native_tables_without_legacy_increase() {
        let p = Plan::new(
            (0x1_4400_0000, 36 * 1024 * 1024),
            (0x1_0000_0000, PRIVATE_BYTES),
            (0x1_8000_0000, gen_inference::MODEL_BYTES),
            gen_inference::MODEL_BYTES,
        )
        .unwrap();
        assert!(p.additional_tables(0x5000_0000, 256 * 1024).unwrap() > 1536);
        assert!(
            BASELINE_TABLES + p.additional_tables(0x5000_0000, 256 * 1024).unwrap() < TABLE_COUNT
        );
        assert_eq!(TABLE_COUNT * 4096, 16 * 1024 * 1024);
        assert_eq!(EXTRA_TABLES * 4096, 14 * 1024 * 1024);
        assert_eq!(BASELINE_TABLES, 512);
    }
    #[test]
    fn arbitrary_or_aliasing_mapping_never_matches_admitted_translation() {
        let p = Plan::new(
            (0x1_4400_0000, 36 * 1024 * 1024),
            (0x1_0000_0000, PRIVATE_BYTES),
            (0x1_8000_0000, 4096),
            4096,
        )
        .unwrap();
        let r = p.rules[5];
        assert!(r.allows(r.address, r.physical, 4096, true, true, false));
        for (va, pa, n, user, w, x) in [
            (r.address, r.physical + 4096, 4096, true, true, false),
            (r.address, r.physical, 4096, true, true, true),
            (
                r.address,
                r.physical,
                PRIVATE_BYTES + 4096,
                true,
                true,
                false,
            ),
            (r.address, r.physical, 4096, false, true, false),
            (u64::MAX, r.physical, 4096, true, true, false),
        ] {
            assert!(!r.allows(va, pa, n, user, w, x));
        }
        assert!(!p.rules[6].allows(capsule::MODEL, p.rules[6].physical, 4096, true, true, false));
        assert!(
            Plan::new(
                (capsule::PRIVATE, 36 * 1024 * 1024),
                (0x1_0000_0000, PRIVATE_BYTES),
                (0x1_8000_0000, 4096),
                4096
            )
            .is_err()
        );
        assert!(table_bound(u64::MAX - 4095, 8192).is_err());
    }
}

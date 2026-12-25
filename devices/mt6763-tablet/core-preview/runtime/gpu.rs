//! Explicit Device Lab checkpoints, selected and scoped at build time.
use gen_boot::{Region, fdt::Fdt, reg64};
use gen_ui::{Canvas, Font};
use ogen_t40_port::{
    gpu::{self, Register, Snapshot},
    pwrap,
};

pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_CHECKPOINT") {
    Some(value) => value.len() == 1 && value.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_DEPENDENCIES_READ_V1"
} else {
    b"OGEN_NATIVE_GPU_DEPENDENCIES_DISABLED_V1"
};
static mut REPORT: Option<Snapshot> = None;
static IRQ_STARTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn validate(tree: &Fdt<'_>) -> Result<(), &'static str> {
    if super::gpu_shader::SAMPLED && !super::gpu_shader::ENABLED {
        return Err("GPU sampling requires the isolated shader owner");
    }
    if super::gpu_shader::EFFECTS && (!super::gpu_shader::ENABLED || super::gpu_shader::SAMPLED) {
        return Err("GPU compositor effects require their separate shader owner");
    }
    if super::gpu_shader::MATERIALS
        && (!super::gpu_shader::ENABLED || super::gpu_shader::SAMPLED || super::gpu_shader::EFFECTS)
    {
        return Err("GPU material probe scope differs");
    }
    if (super::gpu_shader::RASTER || super::gpu_shader::VERTEX)
        && (!super::gpu_shader::ENABLED
            || super::gpu_shader::SAMPLED
            || super::gpu_shader::EFFECTS
            || super::gpu_shader::MATERIALS
            || (super::gpu_shader::RASTER && super::gpu_shader::VERTEX))
    {
        return Err("GPU geometry requires its exclusive bounded shader owner");
    }
    if super::gpu_shader::ENABLED
        && (!super::usb_diag::ENABLED
            || !super::gpu_dma::ENABLED
            || super::gpu_dma::CLEAR_ENABLED
            || super::gpu_job_irq::ENABLED
            || super::gpu_fault::ENABLED)
    {
        return Err("GPU shader requires its isolated DMA and code arena");
    }
    if super::gpu_fault::ENABLED
        && (!super::usb_diag::ENABLED
            || !super::gpu_dma::ENABLED
            || super::gpu_dma::CLEAR_ENABLED
            || super::gpu_job_irq::ENABLED)
    {
        return Err("GPU faults require the separate bounded DMA-only batch");
    }
    if super::gpu_job_irq::ENABLED && !super::gpu_dma::CLEAR_ENABLED {
        return Err("GPU JOB IRQ test requires both bounded DMA and pixel batches");
    }
    if super::gpu_dma::CLEAR_ENABLED && !super::gpu_dma::ENABLED {
        return Err("GPU pixel test requires the qualified DMA path");
    }
    if super::gpu_dma::ENABLED && !super::gpu_memory::ENABLED {
        return Err("GPU DMA requires the qualified empty address-space path");
    }
    if super::gpu_memory::ENABLED && !super::gpu_irq::ENABLED {
        return Err("GPU memory requires the qualified control IRQ path");
    }
    if super::gpu_irq::ENABLED || super::native_scene::ENABLED {
        if super::gpu_irq::ENABLED && !super::gpu_reset::ENABLED {
            return Err("GPU IRQ requires reset qualification");
        }
        let ints = tree
            .required("/mali@13040000", "interrupts")
            .map_err(|_| "GPU IRQ binding")?;
        if ints.len() != 36
            || ints
                .chunks_exact(4)
                .zip([0, 260, 8, 0, 259, 8, 0, 258, 8])
                .any(|(b, v)| gen_boot::be32(b) != Ok(v))
        {
            return Err("Exact GPU IRQ topology required");
        }
        let node = "/interrupt-controller@40001000";
        let ranges = tree
            .required(node, "reg")
            .map_err(|_| "GPU IRQ polarity banks")?;
        if ranges.len() != 64
            || tree.required(node, "compatible").ok() != Some(&b"arm,gic-v3\0"[..])
            || tree.required(node, "mediatek,reg_len_pol0").ok() != Some(&8u32.to_be_bytes())
            || ranges
                .chunks_exact(16)
                .zip([
                    (0x0c000000, 0x40000),
                    (0x0c100000, 0x200000),
                    (0x0c530620, 0x1000),
                    (0x0c530690, 0x1000),
                ])
                .any(|(bytes, (base, size))| reg64(bytes).ok() != Region::new(base, size).ok())
        {
            return Err("Exact GPU two-bank polarity binding required");
        }
    }
    if super::gpu_reset::ENABLED && !super::gpu_identity::ENABLED {
        return Err("GPU reset requires the explicit power lease");
    }
    if super::gpu_identity::ENABLED && !ENABLED {
        return Err("GPU identity requires the dependency checkpoint");
    }
    if !ENABLED && !super::native_scene::ENABLED {
        return Ok(());
    }
    if !super::native_scene::SYSTEM
        && (cfg!(feature = "development-installation")
            || !super::boot_mode::protected_boot_configured()
            || (!super::recovery_trial::ENABLED
                && option_env!("OGEN_T40_RETURN_FASTBOOT") != Some("1")))
    {
        return Err("GPU checkpoint requires a bounded storage-free boot");
    }
    for (node, compatible, base) in [
        (
            "/topckgen@10000000",
            &b"mediatek,topckgen\0"[..],
            0x10000000,
        ),
        ("/apmixed@1000c000", &b"mediatek,apmixed\0"[..], 0x1000c000),
    ] {
        if tree.required(node, "compatible").ok() != Some(compatible)
            || tree.required(node, "reg").ok().and_then(|v| reg64(v).ok())
                != Region::new(base, 4096).ok()
        {
            return Err("GPU dependency register binding");
        }
    }
    let ranges = tree
        .required("/scpsys@10001000", "reg")
        .map_err(|_| "GPU power resources")?;
    if ranges.len() != 96
        || reg64(&ranges[0..16]).ok() != Region::new(0x10001000, 4096).ok()
        || reg64(&ranges[16..32]).ok() != Region::new(0x10006000, 4096).ok()
    {
        return Err("GPU power domain binding");
    }
    if super::gpu_identity::ENABLED || super::native_scene::ENABLED {
        if reg64(&ranges[32..48]).ok() != Region::new(0x1020e000, 4096).ok() {
            return Err("GPU AXI dependency binding");
        }
        for (node, compatible, base, bytes) in [
            (
                "/mfgcfg@13000000",
                &b"mediatek,mfgcfg\0syscon\0"[..],
                0x13000000,
                0x1000,
            ),
            (
                "/mali@13040000",
                &b"arm,malit860\0arm,mali-t86x\0arm,malit8xx\0arm,mali-midgard\0"[..],
                0x13040000,
                0x4000,
            ),
        ] {
            if tree.required(node, "compatible").ok() != Some(compatible)
                || tree.required(node, "reg").ok().and_then(|v| reg64(v).ok())
                    != Region::new(base, bytes).ok()
            {
                return Err("Exact GPU access resources");
            }
        }
    }
    Ok(())
}

struct Bus;
impl gpu::Registers for Bus {
    fn read(&mut self, register: Register) -> u32 {
        unsafe { crate::arch::aarch64::mmio::read32(register.address()) }
    }
}
struct Pmic;
impl pwrap::Registers for Pmic {
    fn read(&mut self, offset: u16) -> Result<u32, pwrap::Error> {
        if offset != pwrap::STATUS {
            return Err(pwrap::Error::Transport);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pwrap::Error> {
        // Only read requests and completion acknowledgements; bit31 can never
        // be set. Addresses are the exact saved PMIC getter contracts.
        let read = offset == pwrap::COMMAND
            && [
                8u32, 0x1146, 0x1162, 0x1160, 0xb86, 0xba2, 0xba0, 0xbc6, 0xbe2, 0xbe0,
            ]
            .into_iter()
            .any(|a| value == (a >> 1) << 16);
        if !(read || offset == pwrap::CLEAR_VALID && value == 1) {
            return Err(pwrap::Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(0x1000d000 + usize::from(offset), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
struct Clock;
impl pwrap::Counter for Clock {
    fn now(&mut self) -> u64 {
        super::feed();
        super::super::ticks()
    }
}

pub fn capture() -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    super::gpu_identity::marker();
    super::gpu_reset::marker();
    super::gpu_irq::marker();
    super::gpu_memory::marker();
    super::gpu_dma::marker();
    if !ENABLED && !super::native_scene::ENABLED {
        return Ok(());
    }
    if !super::boot_mode::protected_boot_armed() {
        return Err("GPU startup requires its armed firmware return");
    }
    // Called once during boot, before IRQs/input/status services. No polling
    // enters the compositor, and no full-screen allocation is made here.
    let report = Snapshot::capture(&mut Bus, &mut Pmic, &mut Clock, super::super::HZ);
    for (i, value) in report.registers.into_iter().enumerate() {
        super::trace::record(0x1d0 + i as u32, u64::from(value), 0);
    }
    for (i, value) in report.rails.into_iter().enumerate() {
        let (value, error) = value.map_or_else(|e| (0, e as u64 + 1), |v| (u64::from(v), 0));
        super::trace::record(0x1e0 + i as u32, value, error);
    }
    super::trace::record(0x1ef, u64::from(report.receipt()), 0);
    if !super::gpu_irq::ENABLED {
        super::gpu_identity::run(report);
    }
    unsafe {
        REPORT = Some(report);
    }
    Ok(())
}
/// Called once after timer::init: by display initialization or the isolated
/// USB diagnostic boot before any UI/service exists. Never by a frame or IRQ.
pub fn interrupts_ready() {
    if !super::gpu_irq::ENABLED || IRQ_STARTED.swap(true, core::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let report = Snapshot::capture(&mut Bus, &mut Pmic, &mut Clock, super::super::HZ);
    super::gpu_identity::run(report);
    unsafe {
        REPORT = Some(report);
    }
}
pub fn snapshot() -> Option<Snapshot> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}

pub(super) fn scene_snapshot() -> Option<Snapshot> {
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}

fn hex(value: u32, bytes: &mut [u8; 8]) -> &str {
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = b"0123456789ABCDEF"[((value >> (28 - i * 4)) & 15) as usize];
    }
    core::str::from_utf8(bytes).unwrap_or("????????")
}
pub fn render(pixels: &mut [u32], report: Snapshot) {
    pixels.fill(0xff10191e);
    let Some(mut c) = Canvas::new(pixels, 800, 1280) else {
        return;
    };
    if super::gpu_dma::ENABLED {
        render_dma(&mut c);
        return;
    }
    if super::gpu_memory::ENABLED {
        render_memory(&mut c, report);
        return;
    }
    if super::gpu_irq::ENABLED {
        render_irq(&mut c, report);
        return;
    }
    if super::gpu_reset::ENABLED {
        render_reset(&mut c, report);
        return;
    }
    c.text(72, 100, "OGEN Device Lab", Font::Title, 0xa0ead8);
    c.text(
        72,
        150,
        if super::gpu_identity::ENABLED {
            "GPU · identité native"
        } else {
            "GPU · alimentation héritée"
        },
        Font::Heading,
        0xffffff,
    );
    c.text(
        72,
        200,
        if super::gpu_identity::ENABLED {
            "Activation bornée, sans rendu GPU"
        } else {
            "Relevé sans activation du GPU"
        },
        Font::Body,
        0xb9c5c3,
    );
    let mut text = [0; 8];
    c.text(72, 256, "Code", Font::Heading, 0xb9c5c3);
    c.text(
        185,
        256,
        hex(report.receipt(), &mut text),
        Font::Title,
        0xa0ead8,
    );
    let identity = super::gpu_identity::snapshot();
    let properties = identity.and_then(|v| v.identity);
    c.text(
        72,
        330,
        if properties.is_some() {
            "Capacités GPU brutes"
        } else {
            "Domaines / horloges"
        },
        Font::Body,
        0xb9c5c3,
    );
    c.text(434, 330, "Alimentations brutes", Font::Body, 0xb9c5c3);
    if let Some(words) = properties {
        for (i, label) in [
            "GPU ID", "L2", "SHADER", "TILER", "MEMORY", "MMU", "AS", "JS",
        ]
        .into_iter()
        .enumerate()
        {
            let y = 375 + i as i32 * 42;
            c.text(72, y, label, Font::Body, 0xb9c5c3);
            c.text(222, y, hex(words[i], &mut text), Font::Heading, 0xffffff);
        }
        if let Some(diagnostic) = identity {
            if let Some(register) = diagnostic.close_register {
                c.text(72, 735, "Reg. arrêt", Font::Body, 0xf9c49f);
                c.text(
                    222,
                    735,
                    hex(register.address() as u32, &mut text),
                    Font::Heading,
                    0xffffff,
                );
                c.text(72, 777, "Valeur", Font::Body, 0xf9c49f);
                c.text(
                    222,
                    777,
                    hex(diagnostic.close_value, &mut text),
                    Font::Heading,
                    0xffffff,
                );
            } else if diagnostic.closed && diagnostic.rail_restored {
                c.text(72, 735, "Arrêt GPU confirmé", Font::Body, 0xa0ead8);
                c.text(72, 777, "Alimentation restaurée", Font::Body, 0xa0ead8);
            }
        }
        c.text(72, 820, "Aucune tâche GPU soumise", Font::Body, 0xb9c5c3);
    } else {
        for (i, register) in Register::ALL.into_iter().enumerate() {
            let y = 375 + i as i32 * 42;
            c.text(72, y, register.label(), Font::Body, 0xb9c5c3);
            c.text(
                222,
                y,
                hex(report.registers[i], &mut text),
                Font::Heading,
                0xffffff,
            );
        }
    }
    for (i, (_, label)) in gpu::RAILS.into_iter().enumerate() {
        let y = 375 + i as i32 * 42;
        c.text(434, y, label, Font::Body, 0xb9c5c3);
        match report.rails[i] {
            Ok(value) => c.text(
                605,
                y,
                &hex(u32::from(value), &mut text)[4..],
                Font::Heading,
                0xffffff,
            ),
            Err(_) => c.text(605, y, "ERREUR", Font::Body, 0xf9c49f),
        }
    }
    if let Some(identity) = identity {
        c.text(72, 950, "GPU_ID", Font::Heading, 0xa0ead8);
        c.text(
            220,
            950,
            identity.identity.map_or("NON LU", |v| hex(v[0], &mut text)),
            Font::Title,
            0xffffff,
        );
        c.text(72, 995, "Bilan v2 · succès = 3", Font::Body, 0xb9c5c3);
        c.text(
            410,
            995,
            hex(identity.status_code(), &mut text),
            Font::Heading,
            0xffffff,
        );
        for (i, requested) in identity.requested.into_iter().enumerate() {
            if let Some(value) = requested {
                c.text(
                    605,
                    820 + i as i32 * 42,
                    hex(u32::from(value), &mut text),
                    Font::Body,
                    0xa0ead8,
                );
            }
        }
        c.text(434, 820, "SRAM cible", Font::Body, 0xb9c5c3);
        c.text(434, 862, "VPROC cible", Font::Body, 0xb9c5c3);
    } else {
        c.text(
            72,
            990,
            "GPU_ID : non lu · accès non qualifié",
            Font::Body,
            0xf9c49f,
        );
    }
    c.text(
        72,
        1040,
        "Retour automatique en FASTBOOT après 45 s",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        72,
        1090,
        "Aucun accès au volume chiffré",
        Font::Body,
        0xb9c5c3,
    );
    c.text(72, 1150, "Session", Font::Body, 0xb9c5c3);
    let session = u32::from_be_bytes(super::super::SESSION[16..20].try_into().unwrap());
    c.text(190, 1150, hex(session, &mut text), Font::Body, 0xb9c5c3);
}

fn render_dma(c: &mut Canvas<'_>) {
    let mut text = [0; 8];
    let pixels = super::gpu_dma::CLEAR_ENABLED;
    let session = u32::from_be_bytes(super::super::SESSION[16..20].try_into().unwrap());
    c.text(48, 80, "OGEN Device Lab", Font::Title, 0xa0ead8);
    c.text(560, 80, hex(session, &mut text), Font::Title, 0xffffff);
    c.text(
        48,
        140,
        if pixels {
            "GPU · premiers pixels"
        } else {
            "GPU · lecture et écriture"
        },
        Font::Heading,
        0xffffff,
    );
    c.text(
        48,
        195,
        if pixels {
            "17×17 + 13×19 · tuiles, lignes et gardes"
        } else {
            "3 commandes · zone privée · aucun shader"
        },
        Font::Body,
        0xb9c5c3,
    );
    let dma = if pixels {
        super::gpu_dma::clear_snapshot()
    } else {
        super::gpu_dma::snapshot()
    };
    for (i, (label, value)) in [
        (
            if pixels {
                "Pixels · succès = 30F"
            } else {
                "DMA · succès = 30F"
            },
            dma.map(|r| r.code()),
        ),
        (
            if pixels {
                "DMA · succès = 30F"
            } else {
                "Mémoire · succès = 207"
            },
            if pixels {
                super::gpu_dma::snapshot().map(|r| r.code())
            } else {
                super::gpu_memory::snapshot().map(|r| r.code())
            },
        ),
        (
            "Arrêt · succès = 3",
            super::gpu_identity::snapshot().map(|r| r.status_code()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 270 + i as i32 * 60;
        c.text(48, y, label, Font::Body, 0xb9c5c3);
        c.text(
            450,
            y,
            value.map_or("NON EXÉCUTÉ", |v| hex(v, &mut text)),
            Font::Heading,
            0xffffff,
        );
    }
    if let Some(r) = dma {
        for (i, (label, value)) in [
            ("Jobs terminés", u32::from(r.completed)),
            ("GPU inactif", u32::from(r.quiescent)),
            ("Espace révoqué", u32::from(r.retired)),
            ("Résultat vérifié", u32::from(r.verified)),
            ("Phase", r.phase as u32),
            ("Registre", r.last_register),
            ("Valeur", r.last_value),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 485 + i as i32 * 46;
            c.text(48, y, label, Font::Body, 0xb9c5c3);
            c.text(270, y, hex(value, &mut text), Font::Title, 0xffffff);
        }
        for (i, (label, value)) in [
            ("Jobs envoyés", u32::from(r.submitted)),
            ("Statut job", r.job_status),
            ("Faute MMU", r.mmu_fault),
            ("Adresse LO", r.fault_address as u32),
            ("Adresse HI", (r.fault_address >> 32) as u32),
            ("Éteint", u32::from(r.powered_off)),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 485 + i as i32 * 46;
            c.text(445, y, label, Font::Body, 0xb9c5c3);
            c.text(625, y, hex(value, &mut text), Font::Body, 0xffffff);
        }
        for i in 0..2 {
            let y = 870 + i as i32 * 84;
            c.text(
                48,
                y,
                if i == 0 { "Valeur A" } else { "Valeur B" },
                Font::Body,
                0xb9c5c3,
            );
            c.text(
                205,
                y,
                hex((r.result[i] >> 32) as u32, &mut text),
                Font::Body,
                0xffffff,
            );
            c.text(
                315,
                y,
                hex(r.result[i] as u32, &mut text),
                Font::Body,
                0xffffff,
            );
            c.text(
                445,
                y,
                hex((r.expected[i] >> 32) as u32, &mut text),
                Font::Body,
                0xa0ead8,
            );
            c.text(
                555,
                y,
                hex(r.expected[i] as u32, &mut text),
                Font::Body,
                0xa0ead8,
            );
        }
    }
    if let Some(m) = dma.and_then(|r| r.mismatch) {
        c.text(48, 1000, "Écart mémoire à", Font::Body, 0xf9c49f);
        c.text(
            270,
            1000,
            hex(m.byte_offset, &mut text),
            Font::Body,
            0xffffff,
        );
        for (x, value, color) in [
            (205, (m.observed >> 32) as u32, 0xffffff),
            (315, m.observed as u32, 0xffffff),
            (445, (m.expected >> 32) as u32, 0xa0ead8),
            (555, m.expected as u32, 0xa0ead8),
        ] {
            c.text(x, 1035, hex(value, &mut text), Font::Body, color);
        }
    }
    c.text(
        48,
        1070,
        "Valeurs relues en blanc · attendues en vert",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        1150,
        "Retour automatique FASTBOOT après 45 s",
        Font::Body,
        0xb9c5c3,
    );
}

fn render_memory(c: &mut Canvas<'_>, dependencies: Snapshot) {
    let mut text = [0; 8];
    let session = u32::from_be_bytes(super::super::SESSION[16..20].try_into().unwrap());
    c.text(48, 80, "OGEN Device Lab", Font::Title, 0xa0ead8);
    c.text(560, 80, hex(session, &mut text), Font::Title, 0xffffff);
    c.text(48, 140, "GPU · espace mémoire", Font::Heading, 0xffffff);
    c.text(
        48,
        195,
        "AS0 vide · aucun job · mémoire privée",
        Font::Body,
        0xb9c5c3,
    );
    let memory = super::gpu_memory::snapshot();
    for (i, (label, value)) in [
        ("Mémoire · succès = 207", memory.map(|r| r.code())),
        (
            "IRQ · succès = 203",
            super::gpu_irq::snapshot().map(|r| r.code()),
        ),
        (
            "Arrêt · succès = 3",
            super::gpu_identity::snapshot().map(|r| r.status_code()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 270 + i as i32 * 60;
        c.text(48, y, label, Font::Body, 0xb9c5c3);
        c.text(
            450,
            y,
            value.map_or("NON EXÉCUTÉ", |v| hex(v, &mut text)),
            Font::Heading,
            0xffffff,
        );
    }
    if let Some(r) = memory {
        for (i, (label, value)) in [
            ("Cycles AS0", u32::from(r.cycles)),
            ("Espace révoqué", u32::from(r.root_retired)),
            ("Cache L2 éteint", u32::from(r.l2_off)),
            ("Gardes intactes", u32::from(r.guards_ok)),
            (
                "Phase / arrêt",
                ((r.phase as u32) << 8) | r.close_phase as u32,
            ),
            (
                "Registre",
                r.last_register.map_or(0, |reg| reg.address() as u32),
            ),
            ("Valeur", r.last_value),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 485 + i as i32 * 52;
            c.text(48, y, label, Font::Body, 0xb9c5c3);
            c.text(270, y, hex(value, &mut text), Font::Title, 0xffffff);
        }
        for (i, (label, value)) in [
            ("Racine", 0x48001000),
            ("Réserve", 0x4000),
            ("Coh. capacité", r.coherency_features),
            ("Coh. mode", r.coherency_enable),
            ("TTBR initial", r.initial_transtab),
            ("CFG initial", r.initial_transcfg),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 485 + i as i32 * 52;
            c.text(445, y, label, Font::Body, 0xb9c5c3);
            c.text(625, y, hex(value, &mut text), Font::Body, 0xffffff);
        }
    }
    c.text(
        48,
        915,
        "Tables legacy · 512 entrées invalides",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        985,
        "Aucun accès au coffre ni au framebuffer",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        1040,
        "Retour automatique FASTBOOT après 45 s",
        Font::Body,
        0xb9c5c3,
    );
    c.text(48, 1115, "Code", Font::Body, 0xb9c5c3);
    c.text(
        190,
        1115,
        hex(dependencies.receipt(), &mut text),
        Font::Body,
        0xffffff,
    );
}
fn render_irq(c: &mut Canvas<'_>, dependencies: Snapshot) {
    let mut text = [0; 8];
    c.text(48, 80, "OGEN Device Lab", Font::Title, 0xa0ead8);
    c.text(
        48,
        140,
        "GPU · interruptions natives",
        Font::Heading,
        0xffffff,
    );
    c.text(
        48,
        195,
        "Deux resets vers le CPU · aucun DMA",
        Font::Body,
        0xb9c5c3,
    );
    let reset = super::gpu_reset::snapshot();
    let identity = super::gpu_identity::snapshot();
    let irq = super::gpu_irq::snapshot();
    for (i, (label, value)) in [
        ("Reset · succès = 3", reset.map(|r| r.code())),
        ("IRQ · succès = 203", irq.map(|r| r.code())),
        ("Arrêt · succès = 3", identity.map(|r| r.status_code())),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 270 + i as i32 * 60;
        c.text(48, y, label, Font::Body, 0xb9c5c3);
        c.text(
            410,
            y,
            value.map_or("NON EXÉCUTÉ", |v| hex(v, &mut text)),
            Font::Heading,
            0xffffff,
        );
    }
    if let Some(r) = irq {
        for (i, (label, value)) in [
            ("IRQ reçues", r.count),
            ("État GPU IRQ", r.raw),
            ("Registre", r.last_register),
            ("Valeur LO", r.last_value as u32),
            ("Valeur HI", (r.last_value >> 32) as u32),
            ("Pol. initiale", r.polarity_before.unwrap_or(u32::MAX)),
            ("Pol. active", r.polarity_configured.unwrap_or(u32::MAX)),
            ("Pol. restaurée", u32::from(r.polarity_restored)),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 485 + i as i32 * 45;
            c.text(48, y, label, Font::Body, 0xb9c5c3);
            c.text(245, y, hex(value, &mut text), Font::Title, 0xffffff);
        }
        if let Some(s) = r.before {
            for (i, (label, value)) in [
                ("GIC CTRL", s.control),
                ("GIC TYPER", s.typer),
                ("GROUP lu", s.group),
                ("ENABLE", s.enabled),
                ("PENDING", s.pending),
                ("ACTIVE", s.active),
                ("CONFIG", s.configuration),
                ("PRIORITÉ", u32::from(s.priority)),
                ("ROUTE LO", s.route as u32),
                ("ROUTE HI", (s.route >> 32) as u32),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 485 + i as i32 * 45;
                c.text(435, y, label, Font::Body, 0xb9c5c3);
                c.text(600, y, hex(value, &mut text), Font::Body, 0xffffff);
            }
        }
    }
    if let Some(id) = identity
        && let Some(reg) = id.close_register
    {
        c.text(48, 865, "Reg. arrêt", Font::Body, 0xf9c49f);
        c.text(
            245,
            865,
            hex(reg.address() as u32, &mut text),
            Font::Body,
            0xffffff,
        );
        c.text(48, 910, "Valeur arrêt", Font::Body, 0xf9c49f);
        c.text(
            245,
            910,
            hex(id.close_value, &mut text),
            Font::Body,
            0xffffff,
        );
    }
    c.text(
        48,
        985,
        "IRQ GPU : 290 · IRQ jobs/MMU non testées",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        1040,
        "Retour automatique FASTBOOT après 45 s",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        1090,
        "Aucun accès au volume chiffré",
        Font::Body,
        0xb9c5c3,
    );
    let session = u32::from_be_bytes(super::super::SESSION[16..20].try_into().unwrap());
    c.text(48, 1160, "Session", Font::Body, 0xb9c5c3);
    c.text(190, 1160, hex(session, &mut text), Font::Body, 0xffffff);
    c.text(455, 1160, "Code", Font::Body, 0xb9c5c3);
    c.text(
        540,
        1160,
        hex(dependencies.receipt(), &mut text),
        Font::Body,
        0xffffff,
    );
}

fn render_reset(c: &mut Canvas<'_>, dependencies: Snapshot) {
    use ogen_t40_port::gpu::control::PROPERTY_LABELS;
    let mut text = [0; 8];
    c.text(48, 70, "OGEN Device Lab", Font::Title, 0xa0ead8);
    c.text(48, 125, "GPU · reset et capacités", Font::Heading, 0xffffff);
    c.text(
        48,
        175,
        "Deux resets · aucun rendu ni DMA",
        Font::Body,
        0xb9c5c3,
    );
    let reset = super::gpu_reset::snapshot();
    let identity = super::gpu_identity::snapshot();
    c.text(48, 232, "Reset · succès = 3", Font::Body, 0xb9c5c3);
    c.text(
        385,
        232,
        reset.map_or("NON EXÉCUTÉ", |r| hex(r.code(), &mut text)),
        Font::Title,
        0xffffff,
    );
    c.text(48, 275, "Arrêt / alimentation", Font::Body, 0xb9c5c3);
    c.text(
        385,
        275,
        identity.map_or("NON EXÉCUTÉ", |r| hex(r.status_code(), &mut text)),
        Font::Title,
        0xffffff,
    );
    if let Some(report) = reset {
        if report.code() == 3 {
            c.text(
                48,
                325,
                "2 / 2 confirmés · capacités stables",
                Font::Body,
                0xa0ead8,
            );
        } else {
            c.text(48, 325, "Registre / valeur", Font::Body, 0xf9c49f);
            c.text(
                290,
                325,
                hex(
                    report.last_register.map_or(0, |r| r.address() as u32),
                    &mut text,
                ),
                Font::Body,
                0xffffff,
            );
            c.text(
                500,
                325,
                hex(report.last_value, &mut text),
                Font::Body,
                0xffffff,
            );
        }
        if let Some(words) = report.properties {
            for (i, (label, value)) in PROPERTY_LABELS.into_iter().zip(words).enumerate() {
                let x = 48 + (i / 21) as i32 * 365;
                let y = 390 + (i % 21) as i32 * 29;
                c.text(x, y, label, Font::Body, 0xb9c5c3);
                c.text(x + 180, y, hex(value, &mut text), Font::Body, 0xffffff);
            }
        }
    }
    if let Some(id) = identity
        && let Some(r) = id.close_register
    {
        c.text(48, 1030, "Reg. arrêt / valeur", Font::Body, 0xf9c49f);
        c.text(
            310,
            1030,
            hex(r.address() as u32, &mut text),
            Font::Body,
            0xffffff,
        );
        c.text(
            500,
            1030,
            hex(id.close_value, &mut text),
            Font::Body,
            0xffffff,
        );
    }
    c.text(
        48,
        1080,
        "Retour automatique FASTBOOT après 45 s",
        Font::Body,
        0xb9c5c3,
    );
    c.text(
        48,
        1120,
        "Interruptions GPU non activées · coffre inaccessible",
        Font::Body,
        0xb9c5c3,
    );
    c.text(48, 1180, "Session", Font::Body, 0xb9c5c3);
    let session = u32::from_be_bytes(super::super::SESSION[16..20].try_into().unwrap());
    c.text(190, 1180, hex(session, &mut text), Font::Body, 0xb9c5c3);
    c.text(455, 1180, "Code", Font::Body, 0xb9c5c3);
    c.text(
        540,
        1180,
        hex(dependencies.receipt(), &mut text),
        Font::Body,
        0xb9c5c3,
    );
}

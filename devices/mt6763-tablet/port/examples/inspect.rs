//! Read a private DTB locally; print only nonidentifying resource diagnostics.
use gen_boot::{Region, fdt::Fdt};
use ogen_t40_port::{boot::Resources, handoff, memory::Inventory, scanout::Scanout};

fn main() {
    if let Err(error) = inspect() {
        eprintln!("T40 handoff rejected: {error}");
        std::process::exit(2);
    }
}

fn inspect() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: inspect LOCAL_DTB")?;
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    if file.metadata().map_err(|error| error.to_string())?.len() > gen_boot::fdt::MAX_BYTES as u64 {
        return Err("DTB exceeds the bounded reader".into());
    }
    let mut bytes = Vec::new();
    // Bound the actual read too: the file could change after metadata().
    use std::io::Read;
    file.take(gen_boot::fdt::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > gen_boot::fdt::MAX_BYTES {
        return Err("DTB grew beyond the bound".into());
    }
    let tree = Fdt::new(&bytes).map_err(|error| format!("{error:?}"))?;
    let resources = Resources::inspect(&tree).map_err(|error| format!("{error:?}"))?;
    let inventory = Inventory::inspect(&bytes).map_err(|error| format!("{error:?}"))?;
    println!("board=k63v2_64_bsp resources={resources:?}");
    println!(
        "reserved={} unresolved={}",
        inventory.reservations().count(),
        inventory.unresolved()
    );
    let framebuffer = handoff::framebuffer(&tree).map_err(|error| format!("{error:?}"))?;
    Scanout::from_handoff(framebuffer).map_err(|error| format!("{error:?}"))?;
    println!("framebuffer={framebuffer:?}");
    let scanout_region = Region::new(
        framebuffer.address as u64,
        framebuffer.reserved_bytes as u64,
    )
    .map_err(|error| format!("{error:?}"))?;
    println!(
        "framebuffer_mapping_2m={:?}",
        inventory.check_owned_mapping(scanout_region, 0x200000)
    );
    println!(
        "framebuffer_retained_mapping_4k={:?}",
        inventory.check_retained_mapping(scanout_region)
    );
    println!(
        "trace={:?}",
        handoff::trace_console(&tree).map_err(|error| format!("{error:?}"))?
    );
    // Only a candidate layout check; it never allocates or maps physical RAM.
    let candidate = [
        Region::new(0x4008_0000, 0x180000).unwrap(),
        Region::new(0x5000_0000, 0x200000).unwrap(),
    ];
    println!("candidate_memory={:?}", inventory.check_claims(&candidate));
    println!("native_execution=unconfirmed production_bsp=unavailable");
    Ok(())
}

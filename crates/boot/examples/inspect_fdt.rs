use gen_boot::fdt::Fdt;

#[path = "../../../devices/mt6763-tablet/handoff.rs"]
mod handoff;

fn main() {
    let path = std::env::args().nth(1).expect("local DTB file");
    let bytes = std::fs::read(path).expect("DTB");
    let tree = Fdt::new(&bytes).expect("bounded DTB");
    println!("{:?}", handoff::framebuffer(&tree));
    println!("{:?}", handoff::trace_console(&tree));
}

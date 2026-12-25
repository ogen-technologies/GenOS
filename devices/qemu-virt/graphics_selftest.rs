//! QEMU/VirGL diagnostic, deliberately outside the common supervisor.
use crate::{console::Console, drivers};
use core::fmt::Write;

pub fn graphics_probe() {
    use gen_graphics::virgl::Encoder;
    let mut gpu = unsafe { drivers::virtio_gpu::Transport::init(super::GPU_TRANSPORT) }
        .expect("GPU transport");
    gpu.context().expect("GPU context");
    let mode = gen_hal::display::ACTIVE;
    gpu.resource(1, 2, 1, 2 | 8, mode.width as u32, mode.height as u32)
        .expect("GPU surface");
    let mut words = [0; 64];
    let mut encoder = Encoder::new(&mut words);
    encoder.command(1, 8, &[1, 1, 1, 0, 0]).unwrap();
    encoder.command(5, 0, &[1, 0, 1]).unwrap();
    encoder
        .command(
            7,
            0,
            &[
                4,
                0.1f32.to_bits(),
                0.4f32.to_bits(),
                0.7f32.to_bits(),
                1.0f32.to_bits(),
                0,
                0,
                0,
            ],
        )
        .unwrap();
    gpu.execute(encoder.words()).expect("GPU clear");
    gpu.scanout(1, mode.width as u32, mode.height as u32)
        .expect("GPU scanout");
    let pixel = super::GPU_DMA + 9 * 1024 * 1024;
    gpu.control(0x106, 0, &[1, 1, pixel as u32, 0, 4, 0])
        .expect("GPU readback backing");
    let ticket = gpu
        .submit(0x206, 1, true, &[0, 0, 0, 1, 1, 1, 0, 0, 1, 0, 4, 4], &[])
        .unwrap();
    gpu.wait(ticket).expect("GPU readback");
    gpu.release(ticket).unwrap();
    let color = unsafe { core::ptr::read_volatile(pixel as *const u32) };
    let _ = writeln!(
        Console,
        "GPU_SELFTEST: virgl clear / {}x{} / pixel={color:08x}",
        mode.width, mode.height
    );
    loop {
        core::hint::spin_loop();
    }
}

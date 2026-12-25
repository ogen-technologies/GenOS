use ogen_t40_port::{
    handoff::Framebuffer,
    scanout::{Layer, Scanout},
};
#[test]
fn only_exact_live_scanout_buffers_can_replace_the_conservative_three_buffer_path() {
    let base = 0x7f140000;
    let s = Scanout::from_handoff(Framebuffer {
        address: base,
        reserved_bytes: 0xdb0000,
        width: 800,
        height: 1280,
        stride: 800,
        buffers: 3,
    })
    .unwrap();
    let empty = Layer {
        enabled: false,
        address: 0,
        width: 0,
        height: 0,
        pitch_bytes: 0,
    };
    let mut l = [empty; 4];
    assert_eq!(s.active_buffers(base, &l), None);
    l[0] = Layer {
        enabled: true,
        address: base + 800 * 1280 * 4,
        width: 800,
        height: 1280,
        pitch_bytes: 3200,
    };
    assert_eq!(s.active_buffers(base, &l), Some(2));
    l[1] = l[0];
    l[1].address = base;
    assert_eq!(s.active_buffers(base, &l), Some(3));
    l[1].address = base - 4;
    assert_eq!(s.active_buffers(base, &l), None);
    l[1].address = base + 4;
    assert_eq!(s.active_buffers(base, &l), None);
    l[1] = empty;
    l[0].width = 799;
    assert_eq!(s.active_buffers(base, &l), None);
    l[0].width = 800;
    l[0].pitch_bytes = 3201;
    assert_eq!(s.active_buffers(base, &l), None);
}

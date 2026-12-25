//! Disposable reference driver proof: one local ARP exchange plus actual MSI.
//! No Internet, secrets, DHCP state, service owner or automatic write retries.
use core::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
};
use gen_hal::{Platform, services::NetworkDevice};
static IRQS: AtomicU64 = AtomicU64::new(0);
pub fn acknowledged() {
    IRQS.fetch_add(1, Ordering::Relaxed);
}
pub fn run() {
    let mut net =
        unsafe { crate::platform::Active::init_network() }.expect("native network controller");
    net.enable_interrupts::<crate::platform::Interrupts>()
        .expect("native network IRQ");
    let deadline = crate::timer::microseconds().saturating_add(5_000_000);
    while !net.can_transmit().expect("native network TX state") {
        assert!(
            crate::timer::microseconds() < deadline,
            "network link deadline"
        );
        core::hint::spin_loop();
    }
    let mac = net.address();
    let mut arp = [0u8; 42];
    arp[..6].fill(255);
    arp[6..12].copy_from_slice(&mac);
    arp[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
    arp[22..28].copy_from_slice(&mac);
    arp[28..32].copy_from_slice(&[10, 0, 2, 15]);
    arp[38..42].copy_from_slice(&[10, 0, 2, 2]);
    net.transmit(&arp).expect("native network local ARP TX");
    let mut packet = [0u8; 1536];
    let mut received = false;
    while crate::timer::microseconds() < deadline {
        if let Some(n) = net.receive(&mut packet).expect("native network RX")
            && n >= 42
            && packet[..6] == mac
            && packet[12..22] == [8, 6, 0, 1, 8, 0, 6, 4, 0, 2]
            && packet[28..32] == [10, 0, 2, 2]
            && packet[32..38] == mac
            && packet[38..42] == [10, 0, 2, 15]
        {
            received = true;
            break;
        }
        core::hint::spin_loop();
    }
    assert!(received, "native network local ARP RX deadline");
    // A packet may precede delivery of its message; retain the driver until ACK.
    while IRQS.load(Ordering::Acquire) == 0 {
        assert!(
            crate::timer::microseconds() < deadline,
            "network IRQ deadline"
        );
        core::hint::spin_loop();
    }
    packet.fill(0);
    drop(net);
    let _ = writeln!(
        crate::console::Console,
        "PC_NETWORK: native local ARP / MSI ACK / retired DMA / PASS"
    );
}

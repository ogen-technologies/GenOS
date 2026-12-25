//! Reusable controller protocols, compiled only when selected by a BSP feature.
#[cfg(feature = "driver-gic")]
pub mod gic;
#[cfg(feature = "driver-virtio-gpu")]
pub mod gpu_renderer;
#[cfg(feature = "driver-pl011")]
pub mod pl011;
#[cfg(feature = "driver-pl031")]
pub mod pl031;
#[cfg(feature = "driver-ramfb")]
pub mod ramfb;
#[cfg(feature = "driver-virtio-gpu")]
pub mod virtio_gpu;
#[cfg(feature = "driver-virtio-gpu")]
pub mod virtio_gpu_cpu;
#[cfg(feature = "driver-virtio-input")]
pub mod virtio_input;
#[cfg(feature = "driver-virtio-net")]
pub mod virtio_net;
#[cfg(feature = "driver-virtio-services")]
pub mod virtio_services;

#[cfg(feature = "driver-pci-virtio")]
pub mod pc;

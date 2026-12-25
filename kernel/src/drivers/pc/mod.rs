//! Reference PC controller implementations, selected only by a native BSP.
#[cfg(feature = "pc-e1000e")]
pub mod e1000e;
#[cfg(feature = "pc-rdseed")]
pub mod entropy;
#[cfg(feature = "pc-input-selftest")]
pub mod input_probe;
#[cfg(feature = "pc-network-selftest")]
pub mod network_probe;
#[cfg(feature = "pc-nvme-selftest")]
pub mod nvme;
pub mod pci;
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-rdseed")))]
pub mod services;
#[cfg(feature = "pc-external-selftest")]
pub mod usb;
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-rdseed")))]
pub mod virtio;

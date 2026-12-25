"""Compatibility facade for graphics negotiation belonging to the QEMU BSP."""
from device_support.qemu_graphics import cache_environment, guest_failed, probe, probe_kernel, resolve_graphics

__all__ = ["cache_environment", "guest_failed", "probe", "probe_kernel", "resolve_graphics"]

"""Compatibility import for the host library owned by devices/support.

Existing developer commands keep their imports; the OS never loads this code.
No hardware discovery, subprocess or device mutation happens on import.
"""
from pathlib import Path

__path__ = [str(Path(__file__).resolve().parents[2] / "devices" / "support")]

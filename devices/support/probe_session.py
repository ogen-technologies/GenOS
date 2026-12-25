"""Bind diagnostic evidence to one prepared image, without an attestation claim."""
import re

# Collector envelope shared by board observers. No successful result may rely
# on a silently truncated native session.
MAX_TRACE_RECORDS = 256

MAGIC = b"OGEN_PROBE_CTX_1"


def extract(raw):
    first = raw.find(MAGIC)
    if first < 0:
        return None
    if raw.find(MAGIC, first + 1) >= 0 or first + 32 > len(raw):
        raise ValueError("Ambiguous or truncated diagnostic context descriptor")
    value = raw[first + 16:first + 32]
    if value == bytes(16):
        raise ValueError("An empty diagnostic session cannot prove freshness")
    return value.hex()


def words(value):
    if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{32}", value):
        raise ValueError("Invalid diagnostic session")
    raw = bytes.fromhex(value)
    if raw == bytes(16):
        raise ValueError("Empty diagnostic session")
    return int.from_bytes(raw[:8], "little"), int.from_bytes(raw[8:], "little")

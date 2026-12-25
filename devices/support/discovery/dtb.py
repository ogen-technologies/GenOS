"""Bounded DTB v17 inventory without board-specific node names.

Format: https://devicetree-specification.readthedocs.io/en/stable/flattened-format.html
All decoded addresses remain declarations. This module never grants ownership.
"""
from dataclasses import dataclass
import struct

MAX_BYTES = 2 * 1024**2
MAX_NODES = 4096
MAX_PROPERTIES = 32768


def number(data):
    if len(data) not in (4, 8):
        raise ValueError("Unsupported cell width")
    return int.from_bytes(data, "big")


def strings(data):
    if not data or data[-1] != 0 or len(data) > 8192:
        raise ValueError("Invalid DT string list")
    return [part.decode("ascii") for part in data[:-1].split(b"\0")]


@dataclass(frozen=True)
class Tree:
    nodes: dict
    reservations: tuple

    def cells(self, node, key, default=None):
        data = self.nodes[node].get(key)
        if data is None:
            if default is None:
                raise ValueError("Missing DT cell count: " + node + "/" + key)
            return default
        if len(data) != 4 or number(data) not in (0, 1, 2):
            raise ValueError("Unsupported DT cell count")
        return number(data)

    def regions(self, path, key="reg"):
        parent = path.rsplit("/", 1)[0] or "/"
        ac, sc = self.cells(parent, "#address-cells", 2), self.cells(parent, "#size-cells", 1)
        value = self.nodes[path].get(key, b"")
        width = 4 * (ac + sc)
        if ac not in (1, 2) or sc not in (1, 2) or not value or len(value) % width or len(value) // width > 256:
            raise ValueError("Missing, truncated or unsupported DT address/size tuple")
        result = []
        for offset in range(0, len(value), width):
            address, size = number(value[offset:offset + ac * 4]), number(value[offset + ac * 4:offset + width])
            if not size or address + size > 2**64:
                raise ValueError("Invalid or overflowing DT region")
            # Translate only an explicitly empty bus mapping. Nonempty ranges
            # need a bus adapter; an omitted ranges is never an identity grant.
            translated = parent == "/"
            bus = parent
            while bus != "/" and self.nodes[bus].get("ranges") == b"":
                bus = bus.rsplit("/", 1)[0] or "/"
                translated = bus == "/"
            result.append({"start": address, "size": size, "physical_translation_known": translated})
        return result


def parse(data):
    if not 40 <= len(data) <= MAX_BYTES:
        raise ValueError("DTB exceeds its bounds")
    magic, total, structure, names, reserved, version, compatible, _, names_size, structure_size = struct.unpack_from(">10I", data)
    if (magic != 0xd00dfeed or total != len(data) or version < 17 or compatible > 17
            or structure % 4 or reserved % 8 or not 40 <= reserved < structure
            or not structure < structure + structure_size <= names
            or not names <= names + names_size <= total):
        raise ValueError("Invalid or overlapping DTB blocks")
    reservations = []
    cursor = reserved
    while cursor + 16 <= structure:
        start, size = struct.unpack_from(">QQ", data, cursor)
        cursor += 16
        if start == size == 0:
            break
        if not size or start + size > 2**64 or len(reservations) == 256:
            raise ValueError("Invalid or unbounded DTB reservation map")
        reservations.append({"start": start, "size": size})
    else:
        raise ValueError("Unterminated DTB reservation map")
    nodes, stack = {}, []
    properties = 0
    cursor, end = structure, structure + structure_size
    closed = False

    def cstring(start, limit):
        stop = data.find(b"\0", start, min(limit, start + 1025))
        if stop == -1:
            raise ValueError("Unterminated or oversized DT name")
        return data[start:stop].decode("ascii"), stop + 1

    while cursor + 4 <= end:
        token = struct.unpack_from(">I", data, cursor)[0]
        cursor += 4
        if token == 1:
            name, cursor = cstring(cursor, end)
            cursor = (cursor + 3) & ~3
            if closed or len(stack) >= 32 or len(nodes) == MAX_NODES or "/" in name or name in (".", ".."):
                raise ValueError("Invalid DT node nesting/name/bounds")
            if not stack:
                if name or nodes:
                    raise ValueError("DTB must contain one unnamed root")
                path = "/"
            else:
                if not name:
                    raise ValueError("Unnamed DT child")
                path = stack[-1].rstrip("/") + "/" + name
            if path in nodes:
                raise ValueError("Duplicate DT node")
            if len(path) > 1024:
                raise ValueError("DT path exceeds its inventory bound")
            nodes[path] = {}
            stack.append(path)
        elif token == 2:
            if not stack:
                raise ValueError("Unbalanced DT end node")
            stack.pop()
            closed = not stack
        elif token == 3:
            if not stack or properties == MAX_PROPERTIES or cursor + 8 > end:
                raise ValueError("Invalid DT property context/bounds")
            length, offset = struct.unpack_from(">II", data, cursor)
            cursor += 8
            if cursor + length > end or offset >= names_size:
                raise ValueError("DT property outside its block")
            name, _ = cstring(names + offset, names + names_size)
            if not name or name in nodes[stack[-1]]:
                raise ValueError("Empty or duplicate DT property")
            nodes[stack[-1]][name] = data[cursor:cursor + length]
            cursor = (cursor + length + 3) & ~3
            properties += 1
        elif token == 4:
            pass
        elif token == 9:
            if stack or not closed or any(data[cursor:end]):
                raise ValueError("Premature DTB end or trailing structure data")
            return Tree(nodes, tuple(reservations))
        else:
            raise ValueError("Unknown DT token")
    raise ValueError("Missing DTB end token")

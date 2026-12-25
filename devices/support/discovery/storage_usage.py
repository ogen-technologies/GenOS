"""Installed-OS filesystem claims, never a free-space or write authorization.

These observations cover only the collector's mount namespace and readable
fstab files. Even a complete capture cannot establish exclusive ownership.
"""
import re


def unescape(value):
    """Decode the four escapes supported by proc mountinfo, in one pass."""
    if len(value) > 1024 or re.search(r"\\(?!040|011|012|134)", value):
        raise ValueError("Unsupported filesystem path escape")
    return re.sub(r"\\(040|011|012|134)", lambda m: chr(int(m[1], 8)), value)


def describe(metadata, fields, *, same_boot=False):
    mounts, configured, gaps = [], [], []
    probes = ("mounted_filesystems", "filesystem_config")
    for key in probes:
        if fields.get(key, {}).get("status") != "ok":
            gaps.append(key)

    def lines(key, limit):
        value = metadata.get(key, {}).get("value", "")
        if len(value.encode("utf-8")) > 65536:
            gaps.append(key + ":size")
            return []
        result = value.splitlines()
        if len(result) > limit:
            gaps.append(key + ":lines")
        return result[:limit]

    for line in lines("mounted_filesystems", 1024):
        try:
            before, after = line.split(" - ", 1)
            columns, tail = before.split(), after.split()
            if (len(columns) < 6 or len(tail) != 3
                    or not re.fullmatch(r"[0-9]+:[0-9]+", columns[2])):
                raise ValueError("Mountinfo fields")
            root, target, source = map(unescape, (columns[3], columns[4], tail[1]))
            # Exclude pseudofs and bind mounts of user subdirectories. This
            # is a summary of observed block filesystems, not all consumers.
            if root != "/" or not source.startswith("/dev/") or columns[2].split(":", 1)[0] == "0":
                continue
            if not target.startswith("/") or len(tail[0]) > 64:
                raise ValueError("Block mount fields")
            item = {"source": source, "mountpoint": target, "filesystem": tail[0],
                    "device_number": columns[2],
                    "read_only": "ro" in columns[5].split(",") or "ro" in tail[2].split(",")}
            if item not in mounts:
                mounts.append(item)
        except ValueError:
            gaps.append("mounted_filesystems:format")

    for line in lines("filesystem_config", 1024):
        columns = line.split("#", 1)[0].split()
        # One-column lines delimit captured files. Header/comments, swap and
        # non-filesystem aliases cannot be interpreted as an owned volume.
        if not columns or len(columns) == 1:
            continue
        if len(columns) not in (4, 5, 6):
            gaps.append("filesystem_config:format")
            continue
        if columns[2] in ("swap", "emmc", "mtd"):
            continue
        try:
            source, target = map(unescape, columns[:2])
            if (not target.startswith("/") and target != "auto") or len(columns[2]) > 64:
                raise ValueError("Filesystem configuration fields")
            flags = {flag.split("=", 1)[0] for flag in columns[4].split(",")} if len(columns) >= 5 else set()
            item = {"source": source, "mountpoint": target, "filesystem": columns[2],
                    "dynamic_mount": target == "auto",
                    "read_only": "ro" in columns[3].split(","),
                    "may_format": "formattable" in flags, "may_resize": "resize" in flags,
                    "encryption_declared": bool(flags & {"encryptable", "forceencrypt", "fileencryption", "forcefdeorfbe", "metadata_encryption"})}
            if item not in configured:
                configured.append(item)
        except ValueError:
            gaps.append("filesystem_config:format")

    if not same_boot:
        gaps.append("collection_boot_coherence")
    return {"source": "installed-os", "capture_complete": not gaps,
            "scope": "collector-mount-namespace-and-readable-fstab",
            "mounted_block_filesystems": mounts, "configured_filesystems": configured,
            "gaps": sorted(set(gaps)), "ownership_established": False, "write_authorized": False}

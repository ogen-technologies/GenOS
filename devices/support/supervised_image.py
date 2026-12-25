"""Review the immutable launch record and executable identity of a release pair.

No USB. The record is data, not a hardware attestation. A qualification image
may differ from its permanent counterpart only in the two reviewed mode bytes
of one ELF object in an R-- load segment. Code, drivers, ownership and all
other payload bytes stay identical.
"""
import hashlib
import struct
from .discovery.bundle import read

SIZE = 64
MAGIC = b'OGENSUPERVISE01\0'
SYMBOL = b'OGEN_RELEASE_SUPERVISION'
MODES = ('permanent', 'qualification', 'boot-fault', 'closure')
LIMITS = {'permanent': None, 'qualification': 660, 'boot-fault': 90, 'closure': 90}


def policy(mode):
    if mode not in MODES:
        raise ValueError('Explicit supervised release mode required')
    tag = MODES.index(mode)
    return MAGIC + struct.pack('<HBBII', 1, tag, tag ^ 255, 600, 660) + bytes(36)


def elf_policy(path, raw, load_address):
    """Find the one exact object and compare all file-backed PT_LOAD bytes."""
    data = read(path, 32 * 1024**2)
    if data[:7] != b'\x7fELF\x02\x01\x01' or len(data) < 64:
        raise ValueError('Little-endian ELF64 required')
    kind, machine, _, _, phoff, shoff = struct.unpack_from('<HHIQQQ', data, 16)
    phsize, phnum, shsize, shnum = struct.unpack_from('<4H', data, 54)
    if (kind != 2 or machine != 183 or phsize != 56 or shsize != 64
            or not 1 <= phnum <= 16 or not 1 <= shnum <= 256
            or phoff + phnum * phsize > len(data) or shoff + shnum * shsize > len(data)):
        raise ValueError('Bounded AArch64 executable tables required')
    segments = [struct.unpack_from('<II6Q', data, phoff + i * phsize) for i in range(phnum)]
    segments = [p for p in segments if p[0] == 1]
    sections = [struct.unpack_from('<II4QII2Q', data, shoff + i * shsize) for i in range(shnum)]
    found = []
    for section in sections:
        if section[1] != 2:
            continue
        offset, size, link, stride = section[4], section[5], section[6], section[9]
        if stride != 24 or size % stride or size > 4 * 1024**2 or link >= shnum or offset + size > len(data):
            raise ValueError('Invalid symbol table')
        names = sections[link]
        if names[4] + names[5] > len(data):
            raise ValueError('Invalid symbol strings')
        strings = data[names[4]:names[4] + names[5]]
        for at in range(offset, offset + size, stride):
            name, info, _, index, value, length = struct.unpack_from('<IBBHQQ', data, at)
            end = strings.find(b'\0', name)
            if name >= len(strings) or end < name:
                raise ValueError('Invalid symbol name')
            if strings[name:end] == SYMBOL:
                if info & 15 != 1 or not 0 < index < shnum or length != SIZE:
                    raise ValueError('Launch policy must be a fixed data object')
                found.append(value)
    if len(found) != 1:
        raise ValueError('One named launch policy object required')
    address = found[0]
    containers = [p for p in segments if p[3] <= address and address + SIZE <= p[3] + p[5]]
    if len(containers) != 1 or containers[0][1] != 4:
        raise ValueError('Launch policy must reside in R-- memory, outside executable or writable data')
    offset = address - load_address
    if offset < 0 or offset + SIZE > len(raw) or raw[offset:offset + SIZE] not in tuple(policy(m) for m in MODES):
        raise ValueError('Raw launch policy differs from the ELF object')
    for _, flags, file, virtual, _, count, memory, _ in segments:
        begin = virtual - load_address
        if (flags not in (4, 5, 6) or count > memory or file + count > len(data)
                or begin < 0 or begin + count > len(raw)):
            raise ValueError('Invalid release load segment')
        actual = bytearray(raw[begin:begin + count])
        if begin <= offset and offset + SIZE <= begin + count:
            actual[offset - begin:offset - begin + SIZE] = policy('permanent')
        if actual != data[file:file + count]:
            raise ValueError('Release payload differs from its compiled ELF')
    return offset


def switch(raw, offset, source, target):
    if type(offset) is not int or offset < 0 or raw[offset:offset + SIZE] != policy(source):
        raise ValueError('Exact immutable source launch policy required')
    return raw[:offset] + policy(target) + raw[offset + SIZE:]


def pair(permanent, qualification, offset, mode='qualification'):
    if mode not in ('qualification','boot-fault','closure'):raise ValueError('Qualification variant required')
    if len(permanent) != len(qualification) or switch(permanent, offset, 'permanent', mode) != qualification:
        raise ValueError('Release pair changed executable or other boot payload bytes')
    return {'schema': 1, 'kind': 'ogen-identical-executable-release-pair',
            'permanent_payload_sha256': hashlib.sha256(permanent).hexdigest(),
            'qualification_payload_sha256': hashlib.sha256(qualification).hexdigest(),
            'launch_policy_offset': offset, 'changed_bytes': [offset + 18, offset + 19],
            'episode_seconds': 34 if mode=='closure' else 600, 'boot_limit_seconds': LIMITS[mode],
            'executable_bytes_identical': True, 'hardware_tested': False,
            'installation_admitted': False}

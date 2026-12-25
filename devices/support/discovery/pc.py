"""PC-specific interpretation of the shared, read-only Linux survey.

This module consumes observations only. Neither a Linux driver, a firmware
table nor this port plan can create a native OGEN driver or deployment grant.
No UUID, network address, disk serial, SMBIOS string or CPU serial is exported.
"""
import hashlib
import json
import re

SCHEMA = 1
MAX_CPUS = 4096
MAX_FEATURES = 512
STATUSES = frozenset(('ok', 'unavailable', 'denied', 'failed', 'oversized'))
TOKEN = re.compile(r'[A-Za-z0-9_.:+/-]{1,128}')
PCI_ADDRESS = re.compile(r'[0-9a-f]{4,8}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]')


def canonical_digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def text_field(item, maximum=65536):
    if not isinstance(item, dict) or item.get('status') not in STATUSES:
        raise ValueError('Invalid PC source status')
    encoded = item.get('data')
    if not isinstance(encoded, str) or len(encoded) > maximum * 2:
        raise ValueError('Invalid PC source bound')
    value = bytes.fromhex(encoded)
    if len(value) > maximum or (item['status'] != 'ok' and value):
        raise ValueError('Invalid PC source payload')
    return value.decode('ascii').strip() if item['status'] == 'ok' else None


def integer(value, maximum=(1 << 64) - 1):
    if not isinstance(value, str) or not re.fullmatch(r'[0-9]{1,20}', value):
        return None
    parsed = int(value)
    return parsed if parsed <= maximum else None


def cpu_list(value):
    """Count Linux CPU list ranges without expanding a potentially huge set."""
    if value is None:
        return None
    ranges = []
    for part in value.split(','):
        match = re.fullmatch(r'([0-9]{1,5})(?:-([0-9]{1,5}))?', part)
        if not match:
            raise ValueError('Invalid CPU range')
        first, last = int(match[1]), int(match[2] or match[1])
        if first > last or last >= MAX_CPUS:
            raise ValueError('CPU range exceeds discovery contract')
        if ranges and first <= ranges[-1][1]:
            raise ValueError('Overlapping CPU ranges')
        ranges.append((first, last))
        if len(ranges) > MAX_CPUS:
            raise ValueError('Too many CPU ranges')
    return sum(last - first + 1 for first, last in ranges)


def cpu_description(metadata):
    raw = text_field(metadata['fields']['cpuinfo'])
    result = {'logical_processors': None, 'online_processors': None,
              'feature_intersection': [], 'identity': {}, 'source': 'installed-os'}
    if raw is not None:
        processors = []
        features = []
        allowed = {'vendor_id', 'cpu family', 'model', 'stepping', 'CPU implementer',
                   'CPU architecture', 'CPU part', 'CPU revision', 'mvendorid', 'marchid'}
        identities = {}
        for line in raw.splitlines():
            key, separator, value = line.partition(':')
            if not separator:
                continue
            key, value = key.strip(), value.strip()
            if key == 'processor' and integer(value, MAX_CPUS - 1) is not None:
                processors.append(int(value))
                if len(processors) > MAX_CPUS:
                    raise ValueError('Too many CPU descriptions')
            elif key in ('flags', 'Features', 'isa'):
                words = value.split()
                if len(words) > MAX_FEATURES or any(TOKEN.fullmatch(word) is None for word in words):
                    raise ValueError('Invalid CPU feature inventory')
                features.append(set(words))
            elif key in allowed and TOKEN.fullmatch(value):
                identities.setdefault(key, set()).add(value)
        result['logical_processors'] = len(set(processors)) or None
        if len(set(processors)) != len(processors):
            raise ValueError('Duplicate CPU descriptions')
        # A feature present on one heterogeneous core cannot be treated as
        # globally available to a kernel which schedules on any core.
        result['feature_intersection'] = sorted(set.intersection(*features)) if features else []
        result['identity'] = {key: sorted(values) for key, values in identities.items()}
    extra = metadata.get('pc_fields', {})
    for source, output in (('cpu_present', 'present_processors'), ('cpu_online', 'online_processors')):
        result[output] = cpu_list(text_field(extra[source], 4096)) if source in extra else None
    return result


def secure_boot(uefi):
    if not isinstance(uefi, dict) or type(uefi.get('present')) is not bool:
        raise ValueError('Invalid UEFI presence observation')
    output = {'present': uefi['present'], 'secure_boot': 'unknown', 'setup_mode': 'unknown',
              'source': 'installed-os', 'hardware_authenticated': False}
    variables = uefi.get('variables', {})
    if not isinstance(variables, dict) or set(variables) - {'SecureBoot', 'SetupMode'}:
        raise ValueError('Invalid UEFI variable inventory')
    for key, target in (('SecureBoot', 'secure_boot'), ('SetupMode', 'setup_mode')):
        if key not in variables:
            continue
        item = variables[key]
        if not isinstance(item, dict) or item.get('status') not in STATUSES:
            raise ValueError('Invalid UEFI variable status')
        if not isinstance(item.get('data'), str) or len(item['data']) > 10:
            raise ValueError('Invalid UEFI variable payload')
        text_field(item, 5) if item['status'] != 'ok' else None
        if item.get('status') == 'ok':
            raw = bytes.fromhex(item['data'])
            if len(raw) != 5 or raw[4] not in (0, 1):
                raise ValueError('Invalid UEFI boolean variable')
            # The first four bytes are efivarfs attributes, not part of the
            # boolean. The value remains an observation, never attestation.
            output[target] = bool(raw[4])
        else:
            output[target + '_source_status'] = item['status']
    return output


def pci_role(device):
    code = device.get('class')
    if not isinstance(code, int):
        return 'unknown'
    base, sub = (code >> 16) & 255, (code >> 8) & 255
    if base == 1:
        return {1: 'ide-storage', 6: 'sata-ahci', 8: 'nvme-storage'}.get(sub, 'storage')
    if base == 2:
        return 'network'
    if base == 3:
        return 'display-gpu'
    if base == 4:
        return 'audio-media'
    if base == 12 and sub == 3:
        return 'usb-host'
    if base == 6:
        return 'bridge'
    return 'other'


def storage_description(peripherals):
    devices = []
    for device in peripherals.get('block_topology', []):
        fields = device['fields']
        def number(name):
            item = fields.get(name, {})
            return integer(item.get('value')) if item.get('status') == 'ok' else None
        sectors = number('size')
        logical = number('queue/logical_block_size')
        if sectors is not None and sectors > ((1 << 64) - 1) // 512:
            raise ValueError('Block size exceeds discovery contract')
        if logical is not None and (logical < 512 or logical > 65536 or logical & (logical - 1)):
            raise ValueError('Invalid logical block size')
        devices.append({'node':device['node'], 'controller_pci':device.get('controller_pci'),
                        'bytes':sectors * 512 if sectors is not None else None,
                        'logical_sector_bytes':logical, 'read_only':number('ro'),
                        'removable':number('removable'), 'owned_by_ogen':False,
                        'native_qualified':False})
    return devices


def display_outputs(peripherals):
    outputs = []
    for device in peripherals.get('display_topology', []):
        connector = re.fullmatch(r'card[0-9]+-([a-zA-Z0-9-]+)', device['node'])
        if connector is None:
            continue
        fields = device['fields']
        status = fields.get('status', {})
        modes = fields.get('modes', {})
        declared = modes['value'].splitlines() if modes.get('status') == 'ok' else []
        outputs.append({'connector':connector[1], 'controller_pci':device.get('controller_pci'),
                        'status':status.get('value') if status.get('status') == 'ok' else None,
                        'modes':list(dict.fromkeys(m for m in declared if re.fullmatch(r'[0-9]{1,5}x[0-9]{1,5}',m))),
                        'native_qualified':False})
    return outputs


def pci_resources(source):
    if source is None:
        return {'status':'not-collected', 'regions':[]}
    value = text_field(source, 4096)
    if value is None:
        return {'status':source['status'], 'regions':[]}
    rows = value.splitlines()
    if len(rows) > 32:
        raise ValueError('Too many PCI resources')
    regions = []
    for index, row in enumerate(rows):
        cells = row.split()
        if len(cells) != 3 or any(re.fullmatch(r'(?:0x)?[a-fA-F0-9]{1,16}', cell) is None for cell in cells):
            raise ValueError('Invalid PCI resource row')
        start, end, flags = (int(cell, 16) for cell in cells)
        if start == end == flags == 0:
            continue
        if end < start or end - start == (1 << 64) - 1:
            raise ValueError('Invalid PCI resource bounds')
        regions.append({'index':index, 'declared_start':start, 'declared_bytes':end-start+1,
                        'flags':flags, 'ownership_verified':False})
    return {'status':'ok', 'regions':regions}


def port_plan(description):
    arch = description['architecture']
    isa_work = {
        'x86_64': ['UEFI entry and ExitBootServices ownership', 'x86_64 paging, GDT/TSS and IDT exceptions',
                   'APIC/IOAPIC and a validated monotonic timer', 'EL0-equivalent user-mode isolation and checked syscall entry'],
        'aarch64': ['UEFI or verified board boot entry', 'Actual GIC/timer/PSCI contract and ACPI or DT resources',
                    'Native memory ownership and DMA reservations'],
        'riscv64': ['SBI boot contract', 'RISC-V paging, traps, timer and interrupt controllers',
                    'User-mode isolation and checked syscall entry'],
    }.get(arch, ['Establish the actual ISA and firmware entry contract'])
    work = [
        {'id': 'firmware-entry', 'observed': description['firmware']['present'],
         'requires': isa_work, 'implemented_for_this_pc': False},
        {'id': 'firmware-memory', 'observed': description['memory']['claimed_bytes'] is not None,
         'requires': ['UEFI memory map, runtime regions and ACPI reservations', 'W^X, guard pages and image/DMA ownership'],
         'implemented_for_this_pc': False},
        {'id': 'dma-isolation', 'observed': description['dma']['groups_observed'] > 0,
         'requires': ['Validate IOMMU tables and controller programming', 'Default-deny DMA for devices until their driver owns its buffers'],
         'implemented_for_this_pc': False},
    ]
    roles = sorted({device['role'] for device in description['pci'] if device['role'] not in ('other', 'bridge')})
    for role in roles:
        work.append({'id': 'driver-' + role, 'observed': True,
                     'requires': ['Exact controller revision and firmware ownership',
                                  'Bounded HAL driver, IRQ/DMA lifetime, revocation and fault recovery'],
                     'implemented_for_this_pc': False})
    by_address = {d['address']:d for d in description['pci']}
    vmd_paths = []
    for controller in description['pci']:
        if controller['role'] != 'nvme-storage':
            continue
        path = [controller['address']]
        while parent := by_address[path[-1]].get('parent_pci'):
            if parent not in by_address or parent in path:
                raise ValueError('Invalid PCI ancestry in port plan')
            path.append(parent)
            if by_address[parent].get('installed_driver') == 'vmd':
                vmd_paths.append(list(reversed(path)))
                break
    if vmd_paths:
        work.append({'id':'intel-vmd-nvme', 'observed':True, 'controller_paths':vmd_paths,
                     'requires':['Discover the VMD configuration aperture and subordinate buses',
                                 'Qualify DMA translation and interrupt routing before binding NVMe'],
                     'implemented_for_this_pc':False})
    routed = [o for o in description.get('display_outputs', []) if o['status']=='connected'
              and by_address.get(o['controller_pci'], {}).get('role')=='display-gpu']
    if len({o['controller_pci'] for o in routed}) > 1:
        work.append({'id':'multi-gpu-scanout', 'observed':True,
                     'outputs':[{'connector':o['connector'],'controller_pci':o['controller_pci']} for o in routed],
                     'requires':['Qualify each active connector on its actual controller',
                                 'Validate handoff, hotplug and suspend on both display paths'],
                     'implemented_for_this_pc':False})
    work.extend([
        {'id': 'safe-live-boot', 'observed': False,
         'requires': ['Independent firmware boot menu and recovery media', 'Disposable boot media; no internal disk writes'],
         'implemented_for_this_pc': False},
        {'id': 'owned-installation', 'observed': False,
         'requires': ['Explicit owned target volume and restorable backup', 'Power, thermal, recovery and candidate-bound Device Lab admission',
                      'Signed architecture/board/version package and rollback policy'],
         'implemented_for_this_pc': False},
    ])
    return {'schema': 1, 'kind': 'ogen-pc-port-plan', 'architecture': arch,
            'description_sha256': description['description_sha256'],
            'native_kernel_available': False, 'installation_ready': False,
            'automatic_flash_available': False,
            'reference_targets': ['qemu-x86-64-uefi'] if arch=='x86_64' else [],
            'reference_target_scope':'virtual-reference-only; no physical driver or installation admission',
            'work': work}


def describe(metadata, facts):
    """Create a public technical description without stable private identity."""
    cpu = cpu_description(metadata)
    memory = text_field(metadata['fields']['memtotal'])
    match = re.search(r'^MemTotal:\s*([0-9]{1,17})\s+kB$', memory or '', re.MULTILINE)
    claimed = int(match[1]) * 1024 if match else None
    if claimed is not None and claimed >= 1 << 64:
        raise ValueError('Invalid PC memory declaration')
    firmware = secure_boot(facts['uefi'])
    devices = []
    for device in facts['pci_devices']:
        if PCI_ADDRESS.fullmatch(device['address']) is None:
            raise ValueError('Invalid PCI address')
        item = {name: device[name] for name in ('address', 'vendor', 'device', 'class', 'revision',
                                               'subsystem_vendor', 'subsystem_device', 'installed_driver',
                                               'iommu_group') if name in device}
        driver = item.get('installed_driver')
        if driver is not None and (not isinstance(driver, str) or TOKEN.fullmatch(driver) is None):
            raise ValueError('Invalid installed driver token')
        item['linux_domain'] = int(device['address'].split(':')[0],16)
        if device.get('parent_pci') is not None:
            item['parent_pci'] = device['parent_pci']
        item['native_segment_verified'] = False
        item['role'] = pci_role(device)
        item['resources'] = pci_resources(device.get('resource'))
        irq = device.get('irq')
        item['linux_irq'] = integer(text_field(irq,128), 1 << 31) if irq is not None else None
        item['native_implemented'] = False
        item['native_qualified'] = False
        devices.append(item)
    extra = metadata.get('pc_fields', {})
    iommu = integer(text_field(extra['iommu_groups'], 4096), 4096) if 'iommu_groups' in extra else None
    output = {
        'schema': SCHEMA, 'kind': 'ogen-pc-description', 'architecture': facts['architecture'],
        'source': 'installed-os', 'hardware_authenticated': False, 'installation_ready': False,
        'cpu': cpu, 'memory': {'claimed_bytes': claimed, 'ownership_verified': False},
        'firmware': firmware, 'pci': devices,
        'acpi': [{'signature': table['signature'], 'revision': table['revision'],
                  'bytes': table['bytes'], 'sha256': table['sha256']} for table in facts['acpi_tables']],
        'dma': {'groups_observed': iommu or 0, 'source_status': extra.get('iommu_groups', {}).get('status', 'not-collected'),
                'isolation_verified': False},
        'storage': storage_description(facts['peripherals']),
        'display_outputs': display_outputs(facts['peripherals']),
        'peripheral_counts': {key: len(value) for key, value in facts['peripherals'].items()},
    }
    # Exclude timestamps, boot IDs, online CPU count and transient radio state.
    # This is an inventory/configuration digest, not a unique physical unit ID.
    material = {'architecture': output['architecture'], 'cpu': {'identity': cpu['identity'],
                'features': cpu['feature_intersection'], 'present_processors': cpu.get('present_processors')},
                'memory_claim': claimed, 'pci': devices, 'acpi': output['acpi'],
                'uefi_present': firmware['present']}
    output['description_sha256'] = canonical_digest(material)
    output['suggested_profile_id'] = 'pc-' + facts['architecture'].replace('_', '-') + '-' + output['description_sha256'][:12]
    issues = []
    if firmware['secure_boot'] is True and firmware['setup_mode'] is True:
        issues.append({'code': 'pc_secure_boot_contradiction', 'reason': 'SecureBoot and SetupMode both report enabled'})
    present, online = cpu.get('present_processors'), cpu.get('online_processors')
    if present is not None and online is not None and online > present:
        issues.append({'code': 'pc_cpu_topology_contradiction', 'reason': 'Online processors exceed present processors'})
    if not facts.get('same_boot_observed'):
        issues.append({'code': 'pc_description_incoherent', 'reason': 'Capture did not establish one boot context'})
    output['port_plan'] = port_plan(output)
    return output, issues


def arguments(parser):
    parser.add_argument('--output', required=True, help='new private report directory; never overwrite')
    parser.add_argument('--bundle', help='replay a verified Linux capture instead of reading this computer')


def collect_report(output, *, survey=None, root=None, machine=None, cache=None):
    """Shared CLI implementation: one local capture, verified offline replay."""
    from pathlib import Path
    from .. import lab
    from . import bundle, linux
    directory = Path(output)
    directory.mkdir(parents=True, mode=0o700, exist_ok=False)
    if survey is None:
        records = linux.capture(root=Path('/') if root is None else root, machine=machine)
        survey = bundle.create('linux-local', records, directory/'capture', cache=cache)
    report = lab.assemble(survey)
    description = report['observations'].get('pc')
    if description is None:
        raise ValueError('PC report requires a Linux survey; no USB transport is inferred')
    report['survey'] = str(Path(survey).resolve())
    lab.write(directory/'report.json', json.dumps(report, indent=2, ensure_ascii=False)+'\n')
    lab.write(directory/'port-plan.json', json.dumps(description['port_plan'], indent=2)+'\n')
    lab.write(directory/'index.html', lab.html(report))
    return directory

"""Portable, read-only Linux survey: ARM64, x86_64 and RISC-V.

No helper binaries, root escalation, shell, driver binding, /dev or register
access. Run explicitly on the target's existing Linux; import its bundle on
the workstation. Firmware tables remain declarations, never boot authority.
"""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import re
import struct
import fnmatch
import time

from . import bundle, pc

MAX_FILES = 256
MAX_TABLE = 256 * 1024
MAX_READS = 8192
MAX_SECONDS = 30
TEXT = {
    'cpuinfo':'proc/cpuinfo','memtotal':'proc/meminfo',
    'interrupt_state':'proc/interrupts','memory_zones':'proc/zoneinfo',
    'iomem':'proc/iomem','kernel_release':'proc/sys/kernel/osrelease',
    'boot_id':'proc/sys/kernel/random/boot_id',
}
ARCHITECTURES = {'aarch64':'aarch64','arm64':'aarch64','x86_64':'x86_64','riscv64':'riscv64'}
PC_TEXT = {'cpu_present':'sys/devices/system/cpu/present',
           'cpu_online':'sys/devices/system/cpu/online'}
CLASSES = {
    'power_supplies':('sys/class/power_supply',('type','status','health','capacity','voltage_now','current_now','temp')),
    'display_topology':('sys/class/drm',('status','enabled','modes')),
    'input_capabilities':('sys/class/input',('name','id/bustype','id/vendor','id/product','capabilities/ev','capabilities/abs','capabilities/key')),
    'block_topology':('sys/class/block',('size','ro','removable','queue/logical_block_size','device/model')),
    'network_drivers':('sys/class/net',('type','operstate','mtu')),
    'usb_device_roles':('sys/bus/usb/devices',('idVendor','idProduct','bDeviceClass','bDeviceSubClass','speed','bMaxPower')),
    'audio_devices':('sys/class/sound',('id',)),
    'video_devices':('sys/class/video4linux',('name','index')),
    'sensor_devices':('sys/bus/iio/devices',('name',)),
    'thermal_state':('sys/class/thermal',('type','temp','policy')),
}


class CaptureBudget:
    """Cooperative time/bytes/work budget, checked before and after each read.

    This is not a hard real-time guarantee for a misbehaving kernel/sysfs file;
    collection is explicit and never happens inside the OS render/service loop.
    """
    def __init__(self):
        self.started = time.monotonic()
        self.bytes = 0
        self.reads = 0

    def check(self):
        if time.monotonic() - self.started > MAX_SECONDS:
            raise ValueError('Linux survey cooperative time budget exceeded')

    def read(self, root, relative, maximum=65536):
        self.check()
        self.reads += 1
        if self.reads > MAX_READS:
            raise ValueError('Linux survey read budget exceeded')
        value = read_field(root, relative, maximum)
        self.bytes += len(value['data']) // 2
        if self.bytes > bundle.MAX_TOTAL:
            raise ValueError('Linux survey source byte budget exceeded')
        self.check()
        return value

    def entries(self, root, relative, pattern='*', statuses=None):
        self.check()
        values = entries(root, relative, pattern, statuses)
        self.check()
        return values


def read_field(root,relative,maximum=65536):
    path=Path(root)/relative
    # sysfs class links are legitimate, but may not escape a fixture/root.
    resolved=path.resolve()
    if not resolved.is_relative_to(Path(root).resolve()):
        raise ValueError('Linux survey source escapes its root')
    try:
        data=bundle.read(resolved,maximum)
        return {'status':'ok','data':data.hex()}
    except PermissionError:
        return {'status':'denied','data':''}
    except FileNotFoundError:
        return {'status':'unavailable','data':''}
    except ValueError:
        return {'status':'oversized','data':''}
    except OSError:
        return {'status':'failed','data':''}


def entries(root,relative,pattern='*',statuses=None):
    folder=Path(root)/relative
    if not folder.resolve().is_relative_to(Path(root).resolve()):
        raise ValueError('Linux survey enumeration escapes its root')
    try:
        # Abort on excess instead of silently omitting the rest of the topology.
        values=[]
        with os.scandir(folder) as iterator:
            for item in iterator:
                if fnmatch.fnmatchcase(item.name,pattern):values.append(folder/item.name)
                if len(values)>MAX_FILES: raise ValueError('Linux survey enumeration budget exceeded')
        if statuses is not None:statuses[relative]='ok'
        return sorted(values)
    except PermissionError:
        if statuses is not None:statuses[relative]='denied'
        return []
    except FileNotFoundError:
        if statuses is not None:statuses[relative]='unavailable'
        return []
    except OSError:
        if statuses is not None:statuses[relative]='failed'
        return []


def capture(*,root=Path('/'),machine=None):
    root=Path(root).resolve()
    budget = CaptureBudget()
    read = lambda relative, maximum=65536: budget.read(root, relative, maximum)
    before=read(TEXT['boot_id'])
    metadata={'schema':1,'architecture':ARCHITECTURES.get(machine or platform.machine(),'unknown'),
              'observed_at':datetime.now(timezone.utc).isoformat(),
              'fields':{key:read(path) for key,path in TEXT.items()},
              'pc_fields':{key:read(path,4096) for key,path in PC_TEXT.items()},
              'boot_id_before':before}
    statuses={};pci=[]
    pci_locations = {}
    for path in budget.entries(root,'sys/bus/pci/devices',statuses=statuses):
        if not pc.PCI_ADDRESS.fullmatch(path.name): continue
        physical = path.resolve()
        if not physical.is_relative_to(root) or physical in pci_locations:
            raise ValueError('Ambiguous PCI device path')
        pci_locations[physical] = path.name
        fields={name:read(str(path.relative_to(root)/name),128)
                for name in ('vendor','device','class','revision','subsystem_vendor','subsystem_device')}
        driver=(path/'driver').resolve()
        group=(path/'iommu_group').resolve()
        pci.append({'address':path.name,'fields':fields,
                    'resource':read(str(path.relative_to(root)/'resource'),4096),
                    'irq':read(str(path.relative_to(root)/'irq'),128),
                    'driver':driver.name if (path/'driver').is_symlink() and driver.is_relative_to(root) else None,
                    'iommu_group':int(group.name) if (path/'iommu_group').is_symlink()
                    and group.is_relative_to(root/'sys/kernel/iommu_groups') and group.name.isdecimal() else None})
    def upstream(path):
        return next((pci_locations[p] for p in path.parents if p in pci_locations), None)

    parents = {address: upstream(path) for path, address in pci_locations.items()}
    for device in pci:
        device['parent_pci'] = parents[device['address']]
    groups = budget.entries(root,'sys/kernel/iommu_groups',statuses=statuses)
    metadata['pc_fields']['iommu_groups'] = {
        'status':statuses['sys/kernel/iommu_groups'],
        'data':str(len([p for p in groups if p.name.isdecimal()])).encode().hex()
        if statuses['sys/kernel/iommu_groups'] == 'ok' else ''}
    acpi={}
    for path in budget.entries(root,'sys/firmware/acpi/tables',statuses=statuses):
        if re.fullmatch(r'[A-Z0-9_]{4}[0-9]{0,3}',path.name):
            acpi[path.name]=read(str(path.relative_to(root)),MAX_TABLE)
    uefi={'present':(root/'sys/firmware/efi').is_dir(),'variables':{}}
    for key in ('SecureBoot','SetupMode'):
        path='sys/firmware/efi/efivars/'+key+'-8be4df61-93ca-11d2-aa0d-00e098032b8c'
        uefi['variables'][key]=read(path,5)
    peripherals={};total=0
    for key,(relative,names) in CLASSES.items():
        devices=[]
        for path in budget.entries(root,relative,statuses=statuses):
            total+=1
            if total>512:raise ValueError('Linux peripheral topology budget exceeded')
            driver=(path/'device/driver').resolve()
            devices.append({'node':path.name,'fields':{name:read(str(path.relative_to(root)/name),4096) for name in names},
                            'installed_driver':driver.name if (path/'device/driver').is_symlink() and driver.is_relative_to(root) else None})
            if key in ('display_topology', 'block_topology'):
                devices[-1]['controller_pci'] = upstream(path.resolve())
        peripherals[key]={'status':statuses[relative],'devices':devices}
    metadata['enumeration']=statuses
    groups={'linux_metadata':metadata,'pci':pci,'acpi':acpi,'uefi':uefi,'peripherals':peripherals}
    records={key:{'data':json.dumps(value,sort_keys=True).encode(),'status':'ok','source':'installed-os'}
             for key,value in groups.items()}
    for key,path in (('fdt','sys/firmware/fdt'),('kernel_config','proc/config.gz'),
                     ('smbios','sys/firmware/dmi/tables/DMI'),
                     ('smbios_entry','sys/firmware/dmi/tables/smbios_entry_point')):
        value=read(path,MAX_TABLE)
        records[key]={'data':bytes.fromhex(value['data']),'status':value['status'],'source':'installed-os'}
    after=read(TEXT['boot_id'])
    records['boot_id_after']={'data':bytes.fromhex(after['data']),'status':after['status'],'source':'installed-os'}
    if sum(len(record['data']) for record in records.values())>bundle.MAX_TOTAL:
        raise ValueError('Linux survey exceeds total capture budget')
    return records


def acpi_table(data):
    if len(data)<36: raise ValueError('Truncated ACPI header')
    length=int.from_bytes(data[4:8],'little')
    if length!=len(data) or sum(data)%256: raise ValueError('ACPI length/checksum mismatch')
    signature=data[:4].decode('ascii')
    result={'signature':signature,'bytes':length,'revision':data[8],
            'oem_id':data[10:16].decode('ascii').strip(),'sha256':bundle.sha256(data)}
    if signature=='APIC':
        if length<44: raise ValueError('Truncated MADT')
        cursor=44; counts={}
        while cursor<length:
            if cursor+2>length or data[cursor+1]<2 or cursor+data[cursor+1]>length:
                raise ValueError('Invalid MADT entry')
            kind=str(data[cursor]); counts[kind]=counts.get(kind,0)+1
            cursor+=data[cursor+1]
        result['interrupt_entry_types']=counts
    elif signature=='MCFG':
        if length<44 or (length-44)%16: raise ValueError('Invalid MCFG table')
        segments=[]
        for offset in range(44,length,16):
            base,segment,start,end=struct.unpack_from('<QHBB',data,offset)
            if start>end or base%4096: raise ValueError('Invalid ECAM region')
            segments.append({'base':base,'segment':segment,'start_bus':start,'end_bus':end})
        result['ecam_declarations']=segments
    return result


def smbios_table(data):
    # Deliberately omit strings, UUIDs and serials from public projections.
    cursor=0; structures=[]
    while cursor<len(data):
        if len(structures)>=MAX_FILES or cursor+4>len(data): raise ValueError('Invalid SMBIOS table bound')
        kind,length,handle=struct.unpack_from('<BBH',data,cursor)
        if length<4 or cursor+length>len(data): raise ValueError('Invalid SMBIOS structure length')
        end=data.find(b'\0\0',cursor+length)
        if end<0: raise ValueError('Missing SMBIOS string terminator')
        structures.append({'type':kind,'length':length,'handle':handle})
        cursor=end+2
        if kind==127:
            if data[cursor:].strip(b'\0'): raise ValueError('Unexpected trailing SMBIOS data')
            break
    return {'structures':structures,'sha256':bundle.sha256(data),'hardware_authenticated':False}


def smbios_entry(data,table_bytes):
    if data.startswith(b'_SM3_'):
        if len(data)<24 or data[6]!=24 or len(data)!=24 or sum(data)%256:
            raise ValueError('Invalid SMBIOS3 entry checksum/length')
        if table_bytes>int.from_bytes(data[12:16],'little'):raise ValueError('SMBIOS3 table exceeds declaration')
        return {'version':f'{data[7]}.{data[8]}','entry_sha256':bundle.sha256(data)}
    if data.startswith(b'_SM_'):
        if len(data)!=31 or data[5]!=31 or sum(data)%256 or data[16:21]!=b'_DMI_' or sum(data[16:31])%256:
            raise ValueError('Invalid SMBIOS2 entry checksum/length')
        if table_bytes!=int.from_bytes(data[22:24],'little'):raise ValueError('SMBIOS2 table length differs')
        return {'version':f'{data[6]}.{data[7]}','entry_sha256':bundle.sha256(data)}
    raise ValueError('Unknown SMBIOS entry signature')


def analyze(records,items):
    metadata=json.loads(records['linux_metadata'])
    if metadata.get('schema')!=1 or metadata.get('architecture') not in (*ARCHITECTURES.values(),'unknown'):
        raise ValueError('Invalid Linux metadata contract')
    fields=metadata['fields']; facts={'architecture':metadata['architecture'],
        'observed_at':metadata['observed_at'],'capture_fields':{},'partition_hashes':{},'bound_drivers':[]}
    for key,item in fields.items():
        if key not in TEXT or item.get('status') not in ('ok','unavailable','denied','failed','oversized'):
            raise ValueError('Invalid Linux source status')
        data=bytes.fromhex(item['data'])
        if len(data)>65536: raise ValueError('Oversized Linux field')
        facts['capture_fields'][key]={'status':item['status'],'bytes':len(data),'source':'installed-os'}
    facts['capture_fields']['architecture']={'status':'ok' if facts['architecture']!='unknown' else 'unavailable'}
    boot=metadata['boot_id_before']
    facts['same_boot_observed']=(boot['status']=='ok' and bool(boot['data'])
        and bytes.fromhex(boot['data'])==records['boot_id_after'])
    facts['pci_devices']=[]
    for device in json.loads(records['pci']):
        address = device.get('address')
        if not isinstance(address, str) or not pc.PCI_ADDRESS.fullmatch(address):
            raise ValueError('Invalid PCI address')
        fields=device['fields']; values={}
        for key,item in fields.items():
            if item['status']=='ok':
                value=bytes.fromhex(item['data']).decode('ascii').strip()
                if not re.fullmatch(r'0x[0-9a-fA-F]{2,8}',value): raise ValueError('Invalid PCI ID')
                values[key]=int(value,16)
                maximum = 0xffffff if key == 'class' else 0xff if key == 'revision' else 0xffff
                if values[key] > maximum:
                    raise ValueError('PCI ID exceeds its field width')
        group = device.get('iommu_group')
        if group is not None and (type(group) is not int or not 0 <= group <= 65535):
            raise ValueError('Invalid PCI IOMMU group')
        facts['pci_devices'].append({'address':device['address'],**values,'installed_driver':device['driver'],
                                    'iommu_group':group, 'parent_pci':device.get('parent_pci'),
                                    'resource':device.get('resource'), 'irq':device.get('irq'),
                                    'board_runtime_verified':False})
    if len(facts['pci_devices'])>MAX_FILES: raise ValueError('Oversized PCI topology')
    parents = {d['address']:d['parent_pci'] for d in facts['pci_devices']}
    if len(parents) != len(facts['pci_devices']):
        raise ValueError('Duplicate PCI address')
    for address in parents:
        visited = set()
        while address is not None:
            if not isinstance(address, str) or address not in parents or address in visited:
                raise ValueError('Invalid PCI ancestry')
            visited.add(address)
            address = parents[address]
    issues=[]; facts['acpi_tables']=[]
    facts['enumeration']=metadata.get('enumeration',{})
    facts['peripherals']={}
    for key,group in json.loads(records.get('peripherals',b'{}')).items():
        if key not in CLASSES or group.get('status') not in ('ok','unavailable','denied','failed') or len(group.get('devices',[]))>MAX_FILES:
            raise ValueError('Invalid peripheral group')
        facts['capture_fields'][key]={'status':group['status'],'source':'installed-os','devices':len(group['devices'])}
        devices=[]
        for node in group['devices']:
            public={'node':node['node'],'installed_driver':node['installed_driver'],'fields':{},'native_qualified':False}
            owner = node.get('controller_pci')
            if owner is not None:
                if key not in ('display_topology', 'block_topology') or not isinstance(owner,str) or owner not in parents:
                    raise ValueError('Unknown peripheral PCI controller')
                public['controller_pci'] = owner
            if not isinstance(public['node'],str) or len(public['node'])>256:raise ValueError('Invalid peripheral node')
            for name,item in node['fields'].items():
                if name not in CLASSES[key][1] or len(item['data'])>8192:raise ValueError('Invalid peripheral source')
                public['fields'][name]={'status':item['status'],'value':bytes.fromhex(item['data']).decode('utf-8',errors='replace').strip()}
            devices.append(public)
        facts['peripherals'][key]=devices
    for key,item in json.loads(records['acpi']).items():
        if item['status']=='ok':
            try: facts['acpi_tables'].append(acpi_table(bytes.fromhex(item['data'])))
            except (ValueError,UnicodeError) as error: issues.append({'code':'acpi_invalid','table':key,'reason':str(error)})
    facts['uefi']=json.loads(records['uefi'])
    if items.get('smbios',{}).get('status')=='ok':
        try:
            facts['smbios']=smbios_table(records['smbios'])
            if items.get('smbios_entry',{}).get('status')=='ok':facts['smbios']['entry']=smbios_entry(records['smbios_entry'],len(records['smbios']))
            else:issues.append({'code':'smbios_entry_unavailable'})
        except ValueError as error: issues.append({'code':'smbios_invalid','reason':str(error)})
    for key in ('fdt','kernel_config'):
        facts['capture_fields'][key]={'status':items[key]['status'],'bytes':len(records[key]),'source':'installed-os'}
    if not facts['same_boot_observed']: issues.append({'code':'collection_coherence_unknown'})
    facts['hardware_graph']={'nodes':[{'id':'pci:'+d['address'],'kind':'pci','declared':True,
        'observed':True,'implemented':False,'qualified':False} for d in facts['pci_devices']],
        'unresolved_dependencies':['power','clock','reset','dma-isolation','firmware-ownership']}
    facts['pc'], pc_issues = pc.describe(metadata, facts)
    issues.extend(pc_issues)
    for key in ('cpu_present', 'cpu_online', 'iommu_groups'):
        item = metadata.get('pc_fields', {}).get(key)
        if item is not None:
            facts['capture_fields'][key] = {'status':item['status'], 'source':'installed-os'}
    facts['capture_fields']['pci'] = {'status':facts['enumeration'].get('sys/bus/pci/devices','not-collected'), 'source':'installed-os'}
    table_statuses=[item.get('status','unavailable') for item in json.loads(records['acpi']).values()]
    readable=bool(facts['acpi_tables'])
    acpi_status=('ok' if readable else 'denied' if 'denied' in table_statuses else 'unavailable')
    facts['capture_fields']['acpi'] = {'status':acpi_status,'source':'installed-os',
        'enumeration_status':facts['enumeration'].get('sys/firmware/acpi/tables','not-collected'),
        'tables_read':len(facts['acpi_tables']),'tables_denied':table_statuses.count('denied')}

    facts['capture_fields']['uefi'] = {'status':'ok' if facts['uefi']['present'] else 'unavailable', 'source':'installed-os'}
    facts['capture_fields']['smbios'] = {'status':items.get('smbios',{}).get('status','not-collected'), 'source':'installed-os'}
    return facts,issues

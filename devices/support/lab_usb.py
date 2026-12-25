"""Bounded read-only OGEN laboratory reports, independent of a board controller.

Private test VID/PID 1209:0001 is NOT a unique identity or a shipping allocation.
Select the original physical USB port AND a fresh image session. No flash,
device reset, arbitrary memory, bulk OUT or kernel-driver detachment exists.
"""
import ctypes as C
import base64
import json
from pathlib import Path
import re
import struct
import time
import zlib

MAX_REPORT=16384
CHUNK=512
VID,PID=0x1209,0x0001
RECORD_PATTERN=r'OGEN_BOOT_V1 id=00050001 stage=[0-9a-f]{8} a=[0-9a-f]{16} b=[0-9a-f]{16}'
RECORD_BYTES=len('OGEN_BOOT_V1 id=00050001 stage=00000000 a=0000000000000000 b=0000000000000000\n')
# The transport envelope, not a particular board's ring capacity, is the
# common bound. Native rings (including the former 128-slot ring) may be smaller.
MAX_RECORDS=(MAX_REPORT-12)//RECORD_BYTES
MAX_CAPTURE_BASE64=4*((MAX_REPORT+2)//3)


def capture(control, session):
    """control(request, offset, size) may only issue vendor IN reads."""
    if not isinstance(session,str) or not re.fullmatch('[0-9a-f]{32}',session):
        raise ValueError('Exact image diagnostic session required')
    info=control(0x50,0,32)
    if len(info)!=32 or info[:8]!=b'OGENLAB1' or info[16:]!=bytes.fromhex(session):
        raise ValueError('USB laboratory identity/session mismatch')
    length,crc=struct.unpack_from('<II',info,8)
    if not 12<length<=MAX_REPORT:raise ValueError('USB report exceeds its envelope')
    body=bytearray()
    for offset in range(0,length,CHUNK):
        size=min(CHUNK,length-offset);chunk=control(0x51,offset,size)
        if len(chunk)!=size:raise ValueError('Truncated USB diagnostic report')
        body.extend(chunk)
    if control(0x50,0,32)!=info or zlib.crc32(body)!=crc:
        raise ValueError('USB diagnostic changed during collection or failed integrity')
    return {'schema':1,'kind':'ogen-lab-usb-capture','diagnostic_session':session,
            'provenance':'native-usb-frozen-envelope','hardware_authenticated':False,
            'bytes':length,'crc32':f'{crc:08x}',
            'payload_base64':base64.b64encode(body).decode('ascii')}


def decode_capture(captured, session):
    """Replay bounded transport bytes; CRC/session are never hardware attestation.

    A capture is retained before the board/trace decoders run. Its mere presence
    grants no native result, so a host parser failure need not lose a whole trial.
    """
    if (not isinstance(session,str) or re.fullmatch('[0-9a-f]{32}',session)is None
            or not isinstance(captured,dict) or captured.get('schema')!=1
            or captured.get('kind')!='ogen-lab-usb-capture'
            or captured.get('diagnostic_session')!=session
            or captured.get('provenance')!='native-usb-frozen-envelope'
            or captured.get('hardware_authenticated')is not False
            or type(captured.get('bytes'))is not int or not 12<captured['bytes']<=MAX_REPORT
            or not isinstance(captured.get('crc32'),str)
            or re.fullmatch('[0-9a-f]{8}',captured['crc32'])is None
            or not isinstance(captured.get('payload_base64'),str)
            or not 1<=len(captured['payload_base64'])<=MAX_CAPTURE_BASE64):
        raise ValueError('Invalid frozen laboratory envelope')
    body=base64.b64decode(captured['payload_base64'],validate=True)
    length,crc=captured['bytes'],int(captured['crc32'],16)
    if len(body)!=length or zlib.crc32(body)!=crc:
        raise ValueError('Frozen laboratory envelope integrity failed')
    signature,end,size=struct.unpack_from('<III',body)
    if signature!=0x43474244 or end!=size or size!=len(body)-12:
        raise ValueError('Incoherent native trace extent')
    text=bytes(body[12:]).decode('ascii')
    records=text.splitlines()
    if (not text.endswith('\n') or not 1<=len(records)<=MAX_RECORDS
            or any(re.fullmatch(RECORD_PATTERN,r)is None for r in records)):
        raise ValueError('Malformed or unbounded structured diagnostic records')
    a,b=struct.unpack('<QQ',bytes.fromhex(session))
    expected=f'OGEN_BOOT_V1 id=00050001 stage=00000001 a={a:016x} b={b:016x}'
    if records[0]!=expected or sum('stage=00000001 'in r for r in records)!=1:
        raise ValueError('Native trace belongs to another or ambiguous session')
    return {'schema':1,'kind':'ogen-lab-usb-report','diagnostic_session':session,
            'provenance':'native-usb-frozen-report','hardware_authenticated':False,
            'bytes':length,'crc32':f'{crc:08x}','records':records}


def receive(control, session, *, preserve=None):
    frozen=capture(control,session)
    if preserve is not None:preserve(frozen)
    return decode_capture(frozen,session)


def replay(report, session):
    """Revalidate a frozen public capture without reconnecting the device.

    Derived GPU booleans are deliberately ignored. Board decoders consume the
    returned records again. Integrity/session checking is shared with receive.
    """
    if (not isinstance(report,dict) or report.get('schema')!=1
            or report.get('kind')!='ogen-lab-usb-report'
            or report.get('provenance')!='native-usb-frozen-report'
            or report.get('diagnostic_session')!=session
            or type(report.get('bytes'))is not int or not 12<report['bytes']<=MAX_REPORT
            or not isinstance(report.get('crc32'),str)
            or re.fullmatch('[0-9a-f]{8}',report['crc32'])is None
            or not isinstance(report.get('records'),list) or not 1<=len(report['records'])<=MAX_RECORDS
            or any(not isinstance(r,str) or len(r)>128 for r in report['records'])):
        raise ValueError('Invalid captured laboratory report')
    text=('\n'.join(report['records'])+'\n').encode('ascii')
    body=struct.pack('<III',0x43474244,len(text),len(text))+text
    if len(body)!=report['bytes']:
        raise ValueError('Captured trace extent differs')
    if not isinstance(session,str) or re.fullmatch('[a-f0-9]{32}',session)is None:
        raise ValueError('Exact captured session required')
    info=b'OGENLAB1'+struct.pack('<II',len(body),int(report['crc32'],16))+bytes.fromhex(session)
    def captured(request,offset,size):
        if request==0x50 and offset==0 and size==32:return info
        if request==0x51 and 0<=offset<len(body) and 0<size<=CHUNK:return body[offset:offset+size]
        raise ValueError('Invalid replay read')
    return receive(captured,session)


def selected_port(serial, root=Path('/sys/bus/usb/devices')):
    """Resolve only an explicitly selected Fastboot unit; ambiguity is fatal."""
    found=[]
    for p in root.iterdir():
        try:
            if (p/'serial').read_text().strip()==serial and re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',p.name):
                found.append(p.name)
        except OSError:pass
    if len(found)!=1:raise ValueError('Selected unit has no unique physical USB port')
    return found[0]


class PortTimeline:
    """Read-only topology evidence from one selected port, never a native receipt.

    No names/serials, access to other devices, or USB transactions. Preserve the
    first 31 transitions and the latest one if the 32-event budget is exhausted.
    Absence of an event does not prove that a short attachment never occurred.
    """
    LIMIT=32

    def __init__(self,port,root=Path('/sys/bus/usb/devices')):
        if not re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',port):
            raise ValueError('Physical USB port required')
        self.port=port;self.path=root/port;self.events=[];self.dropped=0;self.last=None;self.last_ms=-1

    def sample(self,elapsed_ms):
        if type(elapsed_ms)is not int or not 0<=elapsed_ms<=86_400_000:
            raise ValueError('Bounded monotonic observation time required')
        if elapsed_ms<self.last_ms:
            raise ValueError('USB observation clock moved backwards')
        self.last_ms=elapsed_ms
        fields={}
        try:
            for name,pattern in (('idVendor',r'[0-9a-fA-F]{4}'),
                    ('idProduct',r'[0-9a-fA-F]{4}'),('devnum',r'[0-9]{1,3}')):
                with (self.path/name).open('r',encoding='ascii')as f:value=f.read(17).strip()
                if re.fullmatch(pattern,value)is None:raise ValueError('Invalid USB topology field')
                fields[name]=value.lower()
            state={'state':'attached',**fields}
        except FileNotFoundError:
            state={'state':'incomplete' if self.path.exists() else 'absent'}
        except (OSError,UnicodeError,ValueError):
            state={'state':'unreadable'}
        if state==self.last:return False
        self.last=state
        event={'elapsed_ms':elapsed_ms,**state}
        if len(self.events)<self.LIMIT:self.events.append(event)
        else:self.events[-1]=event;self.dropped=min(self.dropped+1,0xffffffff)
        return True

    def result(self):
        return {'schema':1,'physical_usb_port':self.port,'events':[dict(e)for e in self.events],
                'dropped_events':self.dropped,'provenance':'host-usb-topology',
                'native_execution_confirmed':False,'hardware_authenticated':False}

    def reenumerated(self, vendor, product):
        """A complete observed departure and new attachment, not just an ACK.

        Caller must separately revalidate the selected serial and board. This
        reports host topology only; it cannot authenticate a device or prove
        execution of a native image.
        """
        if (not isinstance(vendor, str) or not isinstance(product, str)
                or re.fullmatch('[0-9a-f]{4}', vendor) is None
                or re.fullmatch('[0-9a-f]{4}', product) is None):
            raise ValueError('Explicit USB identity required')
        if len(self.events) < 3 or self.dropped:
            return False
        first, last = self.events[0], self.events[-1]
        return (all(e.get('state') == 'attached' and e.get('idVendor') == vendor
                    and e.get('idProduct') == product for e in (first, last))
                and first.get('devnum') != last.get('devnum')
                and any(e.get('state') == 'absent' for e in self.events[1:-1]))


class EnumerationLog:
    """Best-effort Linux host errors, including attachments absent from sysfs.

    One read after a trial, 3 s deadline / 64 KiB / 64 retained records. Only numeric
    enumeration events from the selected physical port and current boot are
    retained. Product/manufacturer/serial strings are never saved. This host
    evidence cannot validate native execution or replace the session receipt.
    """
    LIMIT=64
    MAX_BYTES=65536

    def __init__(self,port):
        if not re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',port):
            raise ValueError('Physical USB port required')
        self.port=port;self.start_us=time.time_ns()//1000

    def collect(self):
        from .discovery.transports import bounded
        end=time.time_ns()//1000
        result={'schema':1,'physical_usb_port':self.port,'events':[],
                'status':'unavailable','provenance':'host-usb-enumeration',
                'window_limited':False,'native_execution_confirmed':False,
                'hardware_authenticated':False}
        if not 0<=end-self.start_us<=300_000_000:
            result['status']='clock-window-invalid';return result
        stamp=lambda us:f'@{us//1_000_000}.{us%1_000_000:06d}'
        try:
            capture=bounded(['journalctl','--boot=0','--dmesg','--no-pager','--quiet',
                '--output=json','--output-fields=__REALTIME_TIMESTAMP,MESSAGE',
                '--since',stamp(self.start_us),'--until',stamp(end),
                '--lines',str(self.LIMIT+1),'--grep',r'^usb '+re.escape(self.port)+': '],
                maximum=self.MAX_BYTES,seconds=3)
            if capture['status']!='ok':
                result['status']=('no-matches'if capture.get('returncode')==1 and capture['data']==b''
                                  else capture['status']);return result
            raw=capture['data']
            if not isinstance(raw,bytes)or len(raw)>self.MAX_BYTES:raise ValueError('Log bound')
            lines=raw.splitlines()
            if len(lines)>self.LIMIT+1:raise ValueError('Log record bound')
            result['window_limited']=len(lines)>self.LIMIT
            prefix=f'usb {self.port}: '
            events=[]
            for line in lines:
                entry=json.loads(line)
                if not isinstance(entry,dict):raise ValueError('Malformed journal entry')
                message=entry.get('MESSAGE');timestamp=entry.get('__REALTIME_TIMESTAMP')
                if (not isinstance(message,str)or len(message)>512
                        or not isinstance(timestamp,str)or not re.fullmatch(r'[0-9]{1,20}',timestamp)):
                    continue
                timestamp=int(timestamp)
                if not self.start_us<=timestamp<=end or not message.startswith(prefix):continue
                text=message[len(prefix):];event=None
                match=re.fullmatch(r'new (low|full|high|super)-speed USB device number ([0-9]{1,3}) using [A-Za-z0-9_]{1,32}',text)
                if match:event={'kind':'attachment','speed':match[1],'device_number':int(match[2])}
                match=re.fullmatch(r'device descriptor read/([0-9]{1,3}), error (-[0-9]{1,4})',text)
                if match:event={'kind':'descriptor-error','requested_bytes':int(match[1]),'error':int(match[2])}
                match=re.fullmatch(r'device not accepting address ([0-9]{1,3}), error (-[0-9]{1,4})',text)
                if match:event={'kind':'address-error','address':int(match[1]),'error':int(match[2])}
                match=re.fullmatch(r'USB disconnect, device number ([0-9]{1,3})',text)
                if match:event={'kind':'disconnect','device_number':int(match[1])}
                if event is not None:events.append((timestamp,{'elapsed_ms':(timestamp-self.start_us)//1000,**event}))
            # journalctl may return newest first when --grep is active.
            events.sort(key=lambda entry:entry[0])
            result.update(status='ok',events=[entry[1]for entry in events[-self.LIMIT:]])
        except (OSError,ValueError,TypeError):
            # Optional evidence must never prevent BOOT/policy restoration.
            result['status']='unavailable'
        return result


class Descriptor(C.Structure):
    _fields_=[('length',C.c_uint8),('type',C.c_uint8),('usb',C.c_uint16),
        ('device_class',C.c_uint8),('subclass',C.c_uint8),('protocol',C.c_uint8),('packet',C.c_uint8),
        ('vendor',C.c_uint16),('product',C.c_uint16),('version',C.c_uint16),
        ('manufacturer',C.c_uint8),('name',C.c_uint8),('serial',C.c_uint8),('configurations',C.c_uint8)]


class Reader:
    """One libusb context. Per-control timeout 350 ms; no host USB reset."""
    def __init__(self,port,session):
        if not re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',port):raise ValueError('Physical USB port required')
        if not re.fullmatch('[0-9a-f]{32}',session):raise ValueError('Exact session required')
        self.port,self.session=port,session
        self.lib=C.CDLL('libusb-1.0.so.0');self.context=C.c_void_p()
        specs={
            'init':([C.POINTER(C.c_void_p)],C.c_int),'exit':([C.c_void_p],None),
            'get_device_list':([C.c_void_p,C.POINTER(C.POINTER(C.c_void_p))],C.c_ssize_t),
            'free_device_list':([C.POINTER(C.c_void_p),C.c_int],None),
            'get_bus_number':([C.c_void_p],C.c_uint8),
            'get_port_numbers':([C.c_void_p,C.POINTER(C.c_uint8),C.c_int],C.c_int),
            'get_device_descriptor':([C.c_void_p,C.POINTER(Descriptor)],C.c_int),
            'open':([C.c_void_p,C.POINTER(C.c_void_p)],C.c_int),'close':([C.c_void_p],None),
            'control_transfer':([C.c_void_p,C.c_uint8,C.c_uint8,C.c_uint16,C.c_uint16,C.POINTER(C.c_ubyte),C.c_uint16,C.c_uint],C.c_int),
        }
        for name,(args,result) in specs.items():
            f=getattr(self.lib,'libusb_'+name);f.argtypes=args;f.restype=result
        if self.lib.libusb_init(C.byref(self.context))<0:raise OSError('Cannot initialize diagnostic USB reader')
    def close(self):
        if self.context:self.lib.libusb_exit(self.context);self.context=C.c_void_p()
    def collect(self, *, preserve=None):
        devices=C.POINTER(C.c_void_p)();count=self.lib.libusb_get_device_list(self.context,C.byref(devices))
        if count<0:raise OSError('USB enumeration failed')
        try:
            if count>256:raise OSError('USB enumeration exceeds bounds')
            for i in range(count):
                device=devices[i];ports=(C.c_uint8*7)();n=self.lib.libusb_get_port_numbers(device,ports,7)
                if not 1<=n<=7:continue
                physical=f'{self.lib.libusb_get_bus_number(device)}-'+'.'.join(str(ports[j])for j in range(n))
                if physical!=self.port:continue
                descriptor=Descriptor()
                if self.lib.libusb_get_device_descriptor(device,C.byref(descriptor))<0:continue
                if (descriptor.vendor,descriptor.product)!=(VID,PID):continue
                handle=C.c_void_p()
                opened=self.lib.libusb_open(device,C.byref(handle))
                if opened<0:
                    if opened==-3:
                        raise PermissionError('Selected laboratory USB node denied access (libusb -3); administrator USB permission grant required')
                    raise OSError(f'Cannot open selected laboratory USB device (libusb {opened})')
                try:
                    def control(request,offset,size):
                        if (request==0x50 and (offset,size)!=(0,32)) or request not in (0x50,0x51) or not 0<=offset<MAX_REPORT or not 1<=size<=CHUNK:
                            raise ValueError('USB read escaped its public report scope')
                        buffer=(C.c_ubyte*size)()
                        read=self.lib.libusb_control_transfer(handle,0xc0,request,offset,0,buffer,size,350)
                        if read<0:raise OSError(f'Laboratory USB read failed ({read})')
                        return bytes(buffer[:read])
                    return receive(control,self.session,preserve=preserve)
                finally:self.lib.libusb_close(handle)
        finally:self.lib.libusb_free_device_list(devices,1)
        return None

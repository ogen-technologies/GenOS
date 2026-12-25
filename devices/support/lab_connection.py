"""Read-only Linux USB visibility, separate from transport readiness/admission.

Does not start ADB, claim an interface, reset a port, change permissions or
query another device. Product strings are observations, never model identity.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import socket
import time

SYSFS=Path('/sys/bus/usb/devices')
DEVFS=Path('/dev/bus/usb')
PORT=re.compile(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}')


def adb_state(serial,endpoint):
    """Query one selected transport on an explicitly chosen existing server.

    Use the bounded ADB host socket request directly: the adb executable can
    start another server, claim USB interfaces and hide the original conflict.
    No server scan, transport selection change, USB claim or device command.
    """
    if not isinstance(serial,str)or re.fullmatch(r'[A-Za-z0-9._:-]{1,128}',serial)is None:
        raise ValueError('One exact USB serial selector required')
    if not isinstance(endpoint,str)or len(endpoint)>180:
        raise ValueError('One local ADB server socket required')
    tcp=re.fullmatch(r'tcp:(localhost|127\.0\.0\.1):([0-9]{1,5})',endpoint)
    path=None
    if tcp:
        port=int(tcp[2])
        if not 1<=port<=65535:raise ValueError('Invalid local ADB port')
    elif endpoint.startswith('localfilesystem:'):
        path=Path(endpoint.removeprefix('localfilesystem:'))
        if not path.is_absolute()or len(os.fsencode(path))>100 or path.resolve()!=path:
            raise ValueError('One canonical local ADB socket required')
    else:raise ValueError('Only explicit loopback or filesystem ADB sockets are supported')
    result={'endpoint':endpoint,'server_started':False,'device_commands_sent':False,
            'status':'server-unavailable','state':None}
    deadline=time.monotonic()+2
    def exact(stream,size):
        data=bytearray()
        while len(data)<size:
            remaining=deadline-time.monotonic()
            if remaining<=0:raise TimeoutError('ADB observation deadline')
            stream.settimeout(min(1,remaining))
            block=stream.recv(size-len(data))
            if not block:raise ValueError('Incomplete ADB host reply')
            data.extend(block)
        return bytes(data)
    try:
        if path is not None:
            if not stat.S_ISSOCK(path.stat().st_mode):return result
            stream=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM)
            stream.settimeout(1)
            try:stream.connect(str(path))
            except BaseException:
                stream.close();raise
        else:stream=socket.create_connection(('127.0.0.1',port),timeout=1)
        with stream:
            request=f'host-serial:{serial}:get-state'.encode('ascii')
            stream.sendall(f'{len(request):04x}'.encode('ascii')+request)
            reply=exact(stream,4)
            if reply not in (b'OKAY',b'FAIL'):raise ValueError('Invalid ADB host status')
            length=exact(stream,4)
            if re.fullmatch(b'[0-9a-fA-F]{4}',length)is None or int(length,16)>4096:
                raise ValueError('Invalid or oversized ADB host reply')
            value=exact(stream,int(length,16))
            if reply==b'FAIL':
                result['status']='selected-transport-unavailable'
            elif value in (b'device',b'recovery',b'sideload',b'bootloader',b'offline',b'unauthorized'):
                result.update(status='selected-transport',state=value.decode('ascii'))
            else:result['status']='invalid-transport-state'
    except (OSError,ValueError):pass
    return result


def text(path):
    with path.open('rb')as stream:value=stream.read(129)
    if len(value)>128:raise ValueError('USB attribute exceeds its bound')
    return value.decode('utf-8',errors='replace').strip()


def identity(path):
    fields={key:text(path/key)for key in ('serial','idVendor','idProduct','busnum','devnum')}
    if (any(re.fullmatch('[0-9a-fA-F]{4}',fields[k])is None for k in ('idVendor','idProduct'))
            or any(re.fullmatch('[0-9]{1,3}',fields[k])is None for k in ('busnum','devnum'))
            or not 1<=int(fields['busnum'])<=255 or not 1<=int(fields['devnum'])<=127):
        raise ValueError('Invalid USB identity metadata')
    return fields


def inspect(serial,port=None,session=None,*,sysfs=SYSFS,devfs=DEVFS):
    if not isinstance(serial,str)or re.fullmatch(r'[A-Za-z0-9._:-]{1,128}',serial)is None:
        raise ValueError('One exact USB serial selector required')
    if port is not None and (not isinstance(port,str)or PORT.fullmatch(port)is None):
        raise ValueError('One exact physical port required')
    if session is not None and (port is None or not isinstance(session,str)
                               or re.fullmatch('[0-9a-f]{32}',session)is None):
        raise ValueError('A public diagnostic session requires its exact physical port')
    result={'schema':1,'kind':'ogen-device-lab-connection','observed_at':int(time.time()),
            'unit_selector_sha256':hashlib.sha256(serial.encode('ascii')).hexdigest(),
            'device_mutations':False,'adb_server_started':False,'transport_queried':False,
            'hardware_authenticated':False,'installation_admitted':False,
            'sysfs_visible':sysfs.is_dir(),'host_usb_bus_visible':devfs.is_dir(),
            'status':'not-enumerated','matches':[]}
    if not result['sysfs_visible']:
        result['status']='usb-observation-unavailable';return result
    paths=[sysfs/port]if port else list(sysfs.iterdir())
    if len(paths)>1024:raise ValueError('USB observation exceeds its device bound')
    for path in paths:
        if PORT.fullmatch(path.name)is None:continue
        matched=False
        try:
            selected=text(path/'serial')
            if selected not in (serial,session):continue
            matched=True
            before=identity(path)
            by_session=selected!=serial
            if by_session and ((before['idVendor'],before['idProduct'])!=('1209','0001')
                               or text(path/'manufacturer')!='OGEN'
                               or text(path/'product')!='OGEN Device Lab'):
                continue
            interfaces=[]
            for interface in path.glob('*:*'):
                try:
                    values=[int(text(interface/key),16)for key in
                            ('bInterfaceClass','bInterfaceSubClass','bInterfaceProtocol')]
                    if any(not 0<=value<=255 for value in values):raise ValueError('Invalid USB interface')
                    interfaces.append(dict(zip(('class','subclass','protocol'),values)))
                except FileNotFoundError:continue
            node=devfs/before['busnum'].zfill(3)/before['devnum'].zfill(3)
            try:is_char=stat.S_ISCHR(node.stat().st_mode)
            except FileNotFoundError:is_char=False
            match={'physical_usb_port':path.name,'selected_by':'public-lab-session'if by_session else 'unit-serial',
                   'idVendor':before['idVendor'],'idProduct':before['idProduct'],
                   'interfaces':interfaces,'device_node_visible':is_char,
                   'read_write_access_reported':is_char and os.access(node,os.R_OK|os.W_OK),
                   'adb_interface_declared':any(i=={'class':255,'subclass':66,'protocol':1}for i in interfaces),
                   'fastboot_interface_declared':any(i=={'class':255,'subclass':66,'protocol':3}for i in interfaces)}
            if identity(path)!=before:
                result['status']='changed-during-observation';continue
            result['matches'].append(match)
        except FileNotFoundError:
            # Disappearance is not a diagnosis of a dead battery or of ADB.
            if matched:result['status']='changed-during-observation'
        except (OSError,ValueError):
            if matched:result['status']='usb-observation-incomplete'
    if len(result['matches'])>1:result['status']='ambiguous-selector'
    elif result['matches']:
        result['status']='enumerated'if result['matches'][0]['device_node_visible']else 'host-device-node-unavailable'
    elif not result['host_usb_bus_visible']:
        result['status']='host-usb-namespace-unavailable'
    return result


def arguments(parser):
    parser.add_argument('--serial',required=True)
    parser.add_argument('--usb-port')
    parser.add_argument('--session')
    parser.add_argument('--adb-server',action='append',default=[],
                        help='Explicit existing local ADB socket; repeat at most four times, never starts a server')


def run(args):
    endpoints=getattr(args,'adb_server',[])
    if not isinstance(endpoints,list)or len(endpoints)>4 or len(set(endpoints))!=len(endpoints):
        raise ValueError('At most four distinct explicit ADB server sockets')
    result=inspect(args.serial,args.usb_port,args.session)
    if endpoints:
        result['adb_transports']=[adb_state(args.serial,endpoint)for endpoint in endpoints]
        result['transport_queried']=True
    print(json.dumps(result,indent=2))
    return result

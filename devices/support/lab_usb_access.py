#!/usr/bin/env python3
"""Optional Linux USB permission lease for explicitly selected lab sessions.

Run this standalone file with Python -I and administrator authentication.
Standard library only: no project imports, shell, USB ioctl, boot/flash API,
udev installation or daemon. Grants are tied to opened character-device inodes,
one physical port and up to eight exact public diagnostic session serials.
"""
import argparse
import errno
import json
import os
from pathlib import Path
import re
import signal
import stat
import time


VID,PID='1209','0001'
SYSFS=Path('/sys/bus/usb/devices')
DEVFS=Path('/dev/bus/usb')


def validate(port,sessions,uid,seconds):
    if not isinstance(port,str)or not re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',port):
        raise ValueError('One exact physical USB port required')
    if (not 1<=len(sessions)<=8 or len(set(sessions))!=len(sessions)
            or any(not isinstance(s,str)or not re.fullmatch('[0-9a-f]{32}',s)for s in sessions)):
        raise ValueError('One to eight distinct exact image sessions required')
    if type(uid)is not int or not 1<=uid<=0x7fffffff:
        raise ValueError('Explicit non-root receiving user required')
    if type(seconds)is not int or not 1<=seconds<=900:
        raise ValueError('Permission lease must last 1..900 seconds')


def attribute(directory,name):
    with (directory/name).open('r',encoding='ascii')as stream:value=stream.read(129).strip()
    if not value or len(value)>128:raise ValueError('Invalid USB identity field')
    return value


def identity(port):
    p=SYSFS/port
    values={name:attribute(p,name)for name in
            ('idVendor','idProduct','manufacturer','product','serial','busnum','devnum')}
    if ((values['idVendor'],values['idProduct'])!=(VID,PID)
            or values['manufacturer']!='OGEN' or values['product']!='OGEN Device Lab'
            or not re.fullmatch('[0-9a-f]{32}',values['serial'])):
        return None
    if any(not re.fullmatch('[0-9]{1,3}',values[k])for k in ('busnum','devnum')):
        raise ValueError('Invalid USB device numbers')
    bus,device=int(values['busnum']),int(values['devnum'])
    if not 1<=bus<=255 or not 1<=device<=127:raise ValueError('USB device numbers out of range')
    if bus!=int(port.split('-')[0]):raise ValueError('USB physical bus changed')
    return values['serial'],bus,device


class Grant:
    """Keep the opened inode for restoration; a reused pathname is never touched."""
    def __init__(self,fd,before,session,node,uid):
        self.fd,self.before,self.session,self.node,self.uid=fd,before,session,node,uid

    def restore(self):
        if self.fd is None:return
        fd,self.fd=self.fd,None
        try:
            os.fchown(fd,self.before.st_uid,self.before.st_gid)
            os.fchmod(fd,stat.S_IMODE(self.before.st_mode))
        finally:os.close(fd)


def grant(port,sessions,uid):
    selected=identity(port)
    if selected is None or selected[0]not in sessions:return None
    session,bus,device=selected
    node=DEVFS/f'{bus:03}'/f'{device:03}'
    fd=os.open(node,os.O_RDONLY|os.O_NONBLOCK|os.O_NOFOLLOW|os.O_CLOEXEC)
    lease=None
    try:
        before=os.fstat(fd)
        # USB device major/minor, ownership and ordinary mode must be familiar.
        # Refuse ACLs/special modes instead of silently broadening other users.
        if (not stat.S_ISCHR(before.st_mode)or before.st_rdev!=os.makedev(189,(bus-1)*128+device-1)
                or before.st_uid!=0 or stat.S_IMODE(before.st_mode)not in (0o600,0o640,0o644,0o660,0o664,0o666)
                or 'system.posix_acl_access'in os.listxattr(fd)):
            raise ValueError('Unexpected USB node ownership, mode or ACL; no permission change')
        if identity(port)!=selected:raise ValueError('USB session changed before permission grant')
        lease=Grant(fd,before,session,str(node),uid)
        # Restrict before handing ownership over. This inode disappears on USB
        # disconnect; cleanup restores only it, never a replacement device.
        os.fchmod(fd,0o600)
        os.fchown(fd,uid,before.st_gid)
        return lease
    except BaseException:
        if lease is not None:lease.restore()
        else:os.close(fd)
        raise


def watch(port,sessions,uid,seconds):
    validate(port,sessions,uid,seconds)
    if os.geteuid()!=0:raise PermissionError('Administrator authentication required for the selected USB node')
    caller=os.environ.get('PKEXEC_UID',os.environ.get('SUDO_UID'))
    if caller is not None and caller!=str(uid):raise ValueError('Receiving user differs from authenticated caller')
    leases=[];remaining=set(sessions);deadline=time.monotonic()+seconds
    print('OGEN_USB_ACCESS_READY '+json.dumps({'port':port,'sessions':sessions,'uid':uid,'seconds':seconds}),flush=True)
    try:
        while remaining and time.monotonic()<deadline:
            try:
                lease=grant(port,remaining,uid)
                if lease is not None:
                    leases.append(lease);remaining.remove(lease.session)
                    print('OGEN_USB_ACCESS_GRANTED '+json.dumps({'port':port,'session':lease.session,'node':lease.node,'uid':uid}),flush=True)
            except FileNotFoundError:pass # detached/incomplete sysfs
            time.sleep(0.25)
        # Preserve the last granted session until it disconnects or the lease
        # expires, so the unprivileged reader can finish its bounded transfer.
        while leases and time.monotonic()<deadline:
            try:current=identity(port)
            except (OSError,ValueError):current=None
            if current is None or current[0]not in sessions:break
            time.sleep(0.25)
    finally:
        errors=[]
        for lease in reversed(leases):
            try:lease.restore()
            except OSError as error:
                # Deleted character-device inodes can report device gone.
                if error.errno not in (errno.ENODEV,errno.ENOENT):errors.append(str(error))
        print('OGEN_USB_ACCESS_CLOSED '+json.dumps({'unseen_sessions':sorted(remaining),'restore_errors':errors}),flush=True)
        if errors:raise OSError('USB inode permission restoration failed')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port',required=True)
    parser.add_argument('--session',required=True,action='append')
    parser.add_argument('--uid',required=True,type=int)
    parser.add_argument('--seconds',default=300,type=int)
    args=parser.parse_args()
    def stopped(_signal,_frame):raise KeyboardInterrupt
    signal.signal(signal.SIGTERM,stopped)
    try:watch(args.port,args.session,args.uid,args.seconds)
    except (OSError,ValueError,KeyboardInterrupt)as error:
        parser.exit(1,str(error)or'Interrupted')


if __name__=='__main__':main()

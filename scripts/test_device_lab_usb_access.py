import os
from pathlib import Path
import stat
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import call,patch

from device_support import lab_usb,lab_usb_access as access


class UsbAccess(unittest.TestCase):
    SESSION='12'*16
    PORT='3-2.2'

    def test_explicit_non_root_user_port_sessions_and_time_are_bounded(self):
        access.validate(self.PORT,[self.SESSION],1000,300)
        access.validate(self.PORT,[self.SESSION],1000,900)
        self.assertEqual((int(access.VID,16),int(access.PID,16)),(lab_usb.VID,lab_usb.PID))
        for port,sessions,uid,seconds in [('../3-2.2',[self.SESSION],1000,300),
                (self.PORT,[],1000,300),(self.PORT,[self.SESSION]*2,1000,300),
                (self.PORT,['any'],1000,300),(self.PORT,[f'{n:032x}'for n in range(9)],1000,300),
                (self.PORT,[self.SESSION],0,300),(self.PORT,[self.SESSION],True,300),
                (self.PORT,[self.SESSION],1000,0),(self.PORT,[self.SESSION],1000,901)]:
            with self.assertRaises(ValueError):access.validate(port,sessions,uid,seconds)
        with patch.object(access.os,'geteuid',return_value=1000),patch.object(access,'grant')as grant:
            with self.assertRaises(PermissionError):access.watch(self.PORT,[self.SESSION],1000,1)
            grant.assert_not_called()
        with patch.object(access.os,'geteuid',return_value=0), \
                patch.dict(access.os.environ,{'PKEXEC_UID':'1001'}),patch.object(access,'grant')as grant:
            with self.assertRaises(ValueError):access.watch(self.PORT,[self.SESSION],1000,1)
            grant.assert_not_called()

    def test_identity_reads_only_selected_port_and_refuses_lookalikes(self):
        with tempfile.TemporaryDirectory()as t,patch.object(access,'SYSFS',Path(t)):
            root=Path(t);p=root/self.PORT;p.mkdir()
            values={'idVendor':'1209','idProduct':'0001','manufacturer':'OGEN',
                    'product':'OGEN Device Lab','serial':self.SESSION,'busnum':'3','devnum':'85'}
            for name,value in values.items():(p/name).write_text(value)
            other=root/'3-2.21';other.mkdir();(other/'serial').write_text(self.SESSION)
            self.assertEqual(access.identity(self.PORT),(self.SESSION,3,85))
            for field,value in [('idVendor','0e8d'),('product','Other'),('serial','any')]:
                (p/field).write_text(value);self.assertIsNone(access.identity(self.PORT))
                (p/field).write_text(values[field])
            for field,value in [('serial','x'*129),('devnum','128'),('busnum','4')]:
                (p/field).write_text(value)
                with self.assertRaises(ValueError):access.identity(self.PORT)
                (p/field).write_text(values[field])

    def test_grant_is_bound_to_the_open_inode_and_restores_its_original_permissions(self):
        selected=(self.SESSION,3,85)
        before=SimpleNamespace(st_mode=stat.S_IFCHR|0o644,st_uid=0,st_gid=0,
                               st_rdev=os.makedev(189,340))
        with patch.object(access,'identity',return_value=selected), \
                patch.object(access.os,'open',return_value=19)as opened, \
                patch.object(access.os,'fstat',return_value=before), \
                patch.object(access.os,'listxattr',return_value=[]), \
                patch.object(access.os,'fchmod')as mode,patch.object(access.os,'fchown')as owner, \
                patch.object(access.os,'close')as closed:
            lease=access.grant(self.PORT,{self.SESSION},1000)
            self.assertEqual(opened.call_args.args[0],Path('/dev/bus/usb/003/085'))
            self.assertTrue(opened.call_args.args[1]&os.O_NOFOLLOW)
            mode.assert_called_once_with(19,0o600);owner.assert_called_once_with(19,1000,0)
            closed.assert_not_called()
            lease.restore();lease.restore()
            self.assertEqual(owner.call_args_list,[call(19,1000,0),call(19,0,0)])
            self.assertEqual(mode.call_args_list,[call(19,0o600),call(19,0o644)])
            closed.assert_called_once_with(19)

    def test_wrong_session_regular_file_acl_and_replacement_never_change_permissions(self):
        selected=(self.SESSION,3,85)
        for selected_id in [None,('34'*16,3,85)]:
            with patch.object(access,'identity',return_value=selected_id),patch.object(access.os,'open')as opened:
                self.assertIsNone(access.grant(self.PORT,{self.SESSION},1000));opened.assert_not_called()
        for mode,owner,device,acl,after in [(stat.S_IFREG|0o644,0,os.makedev(189,340),[],selected),
                (stat.S_IFCHR|0o644,1,os.makedev(189,340),[],selected),
                (stat.S_IFCHR|0o644,0,os.makedev(189,341),[],selected),
                (stat.S_IFCHR|0o644,0,os.makedev(189,340),['system.posix_acl_access'],selected),
                (stat.S_IFCHR|0o644,0,os.makedev(189,340),[],('34'*16,3,85))]:
            before=SimpleNamespace(st_mode=mode,st_uid=owner,st_gid=0,st_rdev=device)
            with patch.object(access,'identity',side_effect=[selected,after]), \
                    patch.object(access.os,'open',return_value=19),patch.object(access.os,'fstat',return_value=before), \
                    patch.object(access.os,'listxattr',return_value=acl),patch.object(access.os,'fchmod')as change, \
                    patch.object(access.os,'fchown')as chown,patch.object(access.os,'close')as close:
                with self.assertRaises(ValueError):access.grant(self.PORT,{self.SESSION},1000)
                change.assert_not_called();chown.assert_not_called();close.assert_called_once_with(19)

    def test_failed_grant_restores_instead_of_leaving_a_partial_permission_change(self):
        selected=(self.SESSION,3,85)
        before=SimpleNamespace(st_mode=stat.S_IFCHR|0o644,st_uid=0,st_gid=0,st_rdev=os.makedev(189,340))
        with patch.object(access,'identity',return_value=selected),patch.object(access.os,'open',return_value=19), \
                patch.object(access.os,'fstat',return_value=before),patch.object(access.os,'listxattr',return_value=[]), \
                patch.object(access.os,'fchmod')as mode, \
                patch.object(access.os,'fchown',side_effect=[OSError('grant failed'),None])as owner, \
                patch.object(access.os,'close')as close:
            with self.assertRaises(OSError):access.grant(self.PORT,{self.SESSION},1000)
            self.assertEqual(owner.call_args_list,[call(19,1000,0),call(19,0,0)])
            self.assertEqual(mode.call_args_list,[call(19,0o600),call(19,0o644)])
            close.assert_called_once_with(19)

    def test_interrupted_watcher_restores_the_granted_inode(self):
        lease=SimpleNamespace(session=self.SESSION,node='/dev/bus/usb/003/085')
        from unittest.mock import Mock
        lease.restore=Mock()
        with patch.object(access.os,'geteuid',return_value=0), \
                patch.dict(access.os.environ,{'PKEXEC_UID':'1000'}), \
                patch.object(access,'grant',return_value=lease),patch.object(access.time,'monotonic',return_value=1), \
                patch.object(access.time,'sleep',side_effect=KeyboardInterrupt),patch('builtins.print'):
            with self.assertRaises(KeyboardInterrupt):access.watch(self.PORT,[self.SESSION],1000,1)
            lease.restore.assert_called_once()


if __name__=='__main__':unittest.main()

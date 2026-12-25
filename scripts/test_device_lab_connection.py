import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from device_support import lab_connection as connection


class Connection(unittest.TestCase):
    def tree(self,root,serial='selected',protocol='01'):
        path=root/'sys/3-2.1';path.mkdir(parents=True)
        fields={'serial':serial,'idVendor':'18d1','idProduct':'d001','busnum':'3','devnum':'97'}
        for name,value in fields.items():(path/name).write_text(value+'\n')
        interface=path/'3-2.1:1.0';interface.mkdir()
        for name,value in {'bInterfaceClass':'ff','bInterfaceSubClass':'42','bInterfaceProtocol':protocol}.items():
            (interface/name).write_text(value+'\n')
        return path

    def test_adb_is_inferred_from_the_interface_not_the_misleading_product_id(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);self.tree(root)
            result=connection.inspect('selected',sysfs=root/'sys',devfs=root/'dev')
            match=result['matches'][0]
            self.assertTrue(match['adb_interface_declared'])
            self.assertFalse(match['fastboot_interface_declared'])
            self.assertEqual(result['status'],'host-device-node-unavailable')
            self.assertFalse(result['adb_server_started'])
            self.assertFalse(result['installation_admitted'])

    def test_a_hidden_host_bus_is_not_reported_as_an_absent_physical_device(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);(root/'sys').mkdir()
            result=connection.inspect('selected',sysfs=root/'sys',devfs=root/'dev')
            self.assertEqual(result['status'],'host-usb-namespace-unavailable')
            self.assertFalse(result['device_mutations'])

    def test_a_foreign_unit_or_an_unbound_session_never_becomes_the_selected_device(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);self.tree(root,'foreign')
            result=connection.inspect('selected',sysfs=root/'sys',devfs=root/'dev')
            self.assertEqual(result['matches'],[])

            self.assertNotIn('foreign',json.dumps(result))
        for args in (('selected','../../escape',None),('selected',None,'ab'*16),
                     ('selected','3-2.1','not-a-session')):
            with self.assertRaises(ValueError):connection.inspect(*args)

    def test_regular_files_do_not_masquerade_as_usable_usb_nodes(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);self.tree(root,protocol='03')
            node=root/'dev/003/097';node.parent.mkdir(parents=True);node.write_bytes(b'')
            result=connection.inspect('selected',sysfs=root/'sys',devfs=root/'dev')
            match=result['matches'][0]
            self.assertTrue(match['fastboot_interface_declared'])
            self.assertFalse(match['read_write_access_reported'])

    def test_hubs_without_serials_do_not_masquerade_as_an_unstable_selected_unit(self):
        with tempfile.TemporaryDirectory()as directory:
            root=Path(directory);(root/'sys/3-2.1').mkdir(parents=True);(root/'dev').mkdir()
            result=connection.inspect('selected',sysfs=root/'sys',devfs=root/'dev')
            self.assertEqual(result['status'],'not-enumerated')
            self.assertEqual(result['matches'],[])


class AdbSocket(unittest.TestCase):
    class Stream:
        def __init__(self,reply):self.reply=reply;self.sent=b''
        def __enter__(self):return self
        def __exit__(self,*_):pass
        def settimeout(self,_):pass
        def sendall(self,value):self.sent+=value
        def recv(self,size):
            value=self.reply[:min(size,3)];self.reply=self.reply[len(value):];return value

    def test_existing_selected_server_is_queried_without_starting_or_selecting_usb(self):
        stream=self.Stream(b'OKAY0008sideload')
        with patch.object(connection.socket,'create_connection',return_value=stream)as opened:
            result=connection.adb_state('selected','tcp:localhost:5041')
        self.assertEqual(result['state'],'sideload')
        self.assertEqual(stream.sent,b'001ehost-serial:selected:get-state')
        opened.assert_called_once_with(('127.0.0.1',5041),timeout=1)
        self.assertFalse(result['server_started'])
        self.assertFalse(result['device_commands_sent'])

    def test_a_failed_or_foreign_reply_cannot_supply_a_selected_transport_state(self):
        for reply in (b'FAIL0007foreign',b'OKAY0007foreign',b'OKAYffff',b'OKAY0008short',b'not-adb'):
            with patch.object(connection.socket,'create_connection',return_value=self.Stream(reply)):
                result=connection.adb_state('selected','tcp:localhost:5037')
            self.assertIsNone(result['state'])
            self.assertNotIn('foreign',json.dumps(result))

    def test_a_missing_server_never_launches_another_or_changes_host_state(self):
        with patch.object(connection.socket,'create_connection',side_effect=ConnectionRefusedError):
            result=connection.adb_state('selected','tcp:localhost:5037')
        self.assertEqual(result['status'],'server-unavailable')
        self.assertFalse(result['server_started'])

    def test_remote_sockets_invalid_ports_and_unsafe_selectors_are_rejected_before_connect(self):
        with patch.object(connection.socket,'create_connection')as opened:
            for endpoint in ('tcp:example.org:5037','tcp:localhost:0','tcp:localhost:65536',
                             'localfilesystem:relative.sock','tcp:127.0.0.1:5037\n'):
                with self.assertRaises(ValueError):connection.adb_state('selected',endpoint)
            with self.assertRaises(ValueError):connection.adb_state('selected;other','tcp:localhost:5037')
        opened.assert_not_called()

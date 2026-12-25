"""Companion must handle unknown devices without changing or trusting them."""
from argparse import Namespace
from dataclasses import replace
import gzip
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab, lab_checks, lab_trial, lab_findings
from device_support.discovery import bundle, kernel_config, transports
from device_support.discovery.coverage import DOMAINS, batches, describe
from device_support.lab_adapters import ADAPTERS
from device_support.discovery.dependencies import Index
from device_support.discovery.dtb import Tree
from test_discovery import cells, metadata_fixture, survey, tree_fixture


class PortPlanBounds(unittest.TestCase):
    def test_complete_hardware_port_can_exceed_32_milestones_but_remains_bounded(self):
        from device_support.discovery.planning import read_port_plan
        stages=[{'id':name,'state':'missing','depends_on':[],'acceptance':'bounded'}
                for name in ('recovery','entry','memory','integration','deployment')]
        stages += [{'id':f'checkpoint-{i}','state':'host-tested','depends_on':['entry'],'acceptance':'bounded'} for i in range(123)]
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder)/'plan.json'
            value={'schema':1,'device':'test-device','scope':'device-port','milestones':stages}
            path.write_text(json.dumps(value));self.assertEqual(len(read_port_plan(path,device='test-device')['milestones']),128)
            value['milestones'].append({'id':'checkpoint-overflow','state':'missing','depends_on':[],'acceptance':'bounded'})
            path.write_text(json.dumps(value))
            with self.assertRaisesRegex(ValueError,'bounds'):read_port_plan(path,device='test-device')


class Dependencies(unittest.TestCase):
    def tree(self):
        return Tree({"/": {}, "/clocks":{"phandle":cells(1),"#clock-cells":cells(1)},
            "/gpio":{"phandle":cells(2),"#gpio-cells":cells(2)},
            "/vdd":{"phandle":cells(3)},
            "/pins":{"phandle":cells(4)},"/pins/reset":{"pins":cells(0xa00),"output-high":b""},
            "/i2c":{"#address-cells":cells(1),"#size-cells":cells(0),"clocks":cells(1,11,1,43)},
            "/i2c/touch":{"reg":cells(0x40),"vdd-supply":cells(3),"reset-gpios":cells(2,10,0),"pinctrl-0":cells(4)}},())

    def test_power_clock_pinmux_and_nonphysical_bus_addresses_remain_declared(self):
        tree=self.tree();index=Index(tree)
        clock=index.describe('/i2c')
        self.assertEqual([x['arguments'] for x in clock['references']],[[11],[43]])
        touch=index.describe('/i2c/touch')
        self.assertEqual(touch['declared_bus_address'],0x40)
        self.assertEqual({r['property'] for r in touch['references']},{'vdd-supply','reset-gpios','pinctrl-0'})
        self.assertTrue(all(not r['runtime_verified'] for r in touch['references']))
        pins=next(r for r in touch['references'] if r['property']=='pinctrl-0')
        self.assertEqual(pins['pin_settings'][0]['settings']['pins'],[0xa00])

    def test_unknown_duplicate_and_truncated_providers_do_not_invent_arguments(self):
        for invalid in (cells(9,1),cells(1),b'bad'):
            tree=self.tree();tree.nodes['/i2c']['clocks']=invalid
            self.assertTrue(Index(tree).describe('/i2c')['decoding_gaps'])
        tree=self.tree();tree.nodes['/duplicate']={'phandle':cells(1),'#clock-cells':cells(1)}
        self.assertTrue(Index(tree).describe('/i2c')['decoding_gaps'])

    def test_inherited_and_extended_interrupts_preserve_raw_controller_specifiers(self):
        tree = self.tree()
        tree.nodes['/']['interrupt-parent'] = cells(5)
        tree.nodes['/gic'] = {'phandle': cells(5), '#interrupt-cells': cells(3)}
        tree.nodes['/i2c']['interrupts'] = cells(0, 84, 4)
        tree.nodes['/i2c/touch']['interrupts-extended'] = cells(5, 0, 12, 8)
        result = Index(tree).describe('/i2c')['interrupts']
        self.assertEqual(result['provider'], '/gic')
        self.assertEqual(result['specifiers'], [[0, 84, 4]])
        self.assertFalse(result['runtime_verified'])
        result = Index(tree).describe('/i2c/touch')['references']
        extended = next(item for item in result if item['property'] == 'interrupts-extended')
        self.assertEqual(extended['arguments'], [0, 12, 8])
        tree.nodes['/i2c']['interrupts'] = cells(0, 84)
        self.assertIn('Truncated', Index(tree).describe('/i2c')['interrupts']['decoding_gap'])


class Lab(unittest.TestCase):
    def test_ambiguous_or_wrong_transport_cannot_choose_a_phone(self):
        entries=[{'adapter':'adb-usb','serial':'one','state':'device'},
                 {'adapter':'adb-usb','serial':'two','state':'device'}]
        with patch.object(lab.transports,'enumerate_usb',return_value=entries):
            with self.assertRaises(ValueError):lab.select()
            self.assertEqual(lab.select('one'),('adb-usb','one'))
            with self.assertRaises(ValueError):lab.select('one','fastboot-usb')

    def test_one_offline_report_has_no_usb_raw_bootargs_or_installation_grant(self):
        with tempfile.TemporaryDirectory() as folder:
            directory=survey(Path(folder));output=Path(folder)/'report'
            args=Namespace(bundle=str(directory),serial=None,transport='auto',device=None,output=str(output))
            with patch.object(subprocess,'run') as run,patch.object(subprocess,'Popen') as popen:
                lab.run(args);run.assert_not_called();popen.assert_not_called()
            report=json.loads((output/'report.json').read_text())
            self.assertFalse(report['installation_ready']);self.assertFalse(report['device_mutations'])
            self.assertFalse(report['hardware_authenticated'])
            self.assertNotIn('must-not-be-exported',(output/'index.html').read_text())
            self.assertEqual(output.stat().st_mode&0o777,0o700)
            self.assertEqual((output/'report.json').stat().st_mode&0o777,0o600)
            with self.assertRaises(FileExistsError):lab.run(args)

    def test_local_dashboard_escapes_device_content_and_loads_no_remote_resource(self):
        with tempfile.TemporaryDirectory() as folder:
            report=lab.assemble(survey(Path(folder)))
            report['device']['name']='<script>owned</script>'
            page=lab.html(report)
            self.assertNotIn('<script>',page)
            self.assertIn('&lt;script&gt;owned&lt;/script&gt;',page)
            self.assertIn("default-src 'none'",page)

    def test_unknown_device_keeps_every_domain_and_every_test_in_dependency_order(self):
        domains = describe({})
        self.assertEqual(len(domains), 13)
        self.assertEqual({d['id'] for d in domains}, {d[0] for d in DOMAINS})
        expected = [t['id'] for d in domains for t in d['native_tests']]
        self.assertEqual(len(expected), len(set(expected)))
        seen, grouped = set(), []
        for group in batches(domains):
            self.assertLessEqual(set(group['depends_on']), seen)
            self.assertFalse(group['hardware_passed'])
            self.assertEqual(group['implemented_tests'], [])
            grouped.extend(group['tests'])
            seen.add(group['id'])
        self.assertCountEqual(expected, grouped)
        self.assertTrue(all(t['status'] == 'not-implemented' and not t['hardware_passed']
                            for d in domains for t in d['native_tests']))

    def test_complete_installed_os_claims_never_pass_a_native_test(self):
        fields = {name: {'status': 'ok'} for domain in DOMAINS for name in domain[2]}
        domains = describe({'capture_fields': fields}, 'mt6763-tablet')
        tests = {t['id']: t for d in domains for t in d['native_tests']}
        self.assertTrue(all(d['collection_status'] == 'collected' for d in domains))
        self.assertTrue(all(not t['hardware_passed'] for t in tests.values()))
        self.assertLessEqual(ADAPTERS['mt6763-tablet'].native_tests, tests.keys())
        self.assertEqual(tests['input.bus-status']['status'], 'not-run')
        self.assertEqual(tests['input.calibration']['status'], 'not-run')
        self.assertFalse(tests['input.calibration']['hardware_passed'])
        self.assertEqual(tests['display.vblank']['status'], 'not-implemented')

    def test_old_capture_and_truncated_sources_remain_explicit_gaps(self):
        data = metadata_fixture().replace(b'OGEN_SURVEY_1 pinconf_state 0 \n', b'')
        data = data.replace(b'OGEN_SURVEY_1 clock_state 0 \n',
                            b'OGEN_SURVEY_1 clock_state 0 ' + b'x'.hex().encode() * 65536 + b'\n')
        with tempfile.TemporaryDirectory() as folder:
            report = lab.assemble(survey(Path(folder), metadata=data))
        fields = report['observations']['capture_fields']
        self.assertEqual(fields['pinconf_state']['status'], 'not-collected')
        self.assertEqual(fields['clock_state']['status'], 'partial')
        inputs = next(d for d in report['coverage'] if d['id'] == 'input')
        self.assertIn('pinconf_state', inputs['missing_probes'])
        self.assertIn('clock_state', inputs['missing_probes'])

    def test_passive_unknown_usb_needs_no_adb_and_never_infers_an_architecture(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder); device = root / '3-2.1'; device.mkdir()
            for name, value in (('idVendor', '0e8d'), ('idProduct', '0003'), ('bDeviceClass', 'ff'),
                                ('serial', 'private-serial'), ('product', 'fake-tablet-name')):
                (device / name).write_text(value)
            (device / 'descriptors').write_bytes(bytes(18))
            with patch.object(transports, 'enumerate_usb') as enumeration, patch.object(subprocess, 'Popen') as process:
                records = transports.capture_usb('3-2.1', root)
                enumeration.assert_not_called(); process.assert_not_called()
            capture = bundle.create('usb-descriptors', records, root / 'capture', cache=root / 'cache')
            report = lab.assemble(capture)
            self.assertEqual(report['observations']['architecture'], 'unknown')
            self.assertEqual(len(report['coverage']), 13)
            self.assertFalse(report['installation_ready'])
            text = json.dumps(report)
            for forbidden in ('private-serial', 'fake-tablet-name', '3-2.1'):
                self.assertNotIn(forbidden, text)
            for path in ('../escape', '3-2:1.0', '/etc/passwd', '3-2;reboot'):
                with self.assertRaises(ValueError): transports.capture_usb(path, root)

    def test_capture_brackets_the_complete_transaction_with_a_boot_check(self):
        responses = [{'data': data, 'status': 'ok', 'returncode': 0} for data in
                     (metadata_fixture(), tree_fixture(), b'kernel-config', b'same-boot-token\n')]
        with patch.object(transports.shutil, 'which', return_value='/installed/adb'), \
             patch.object(transports, 'Adb', return_value=Namespace(prefix=['/installed/adb', '-s', 'selected-usb'])), \
             patch.object(transports, 'bounded', side_effect=responses) as execute:
            records = transports.capture('adb-usb', 'selected-usb')
        commands = [call.args[0] for call in execute.call_args_list]
        self.assertIn('/proc/config.gz', commands[-2])
        self.assertIn('/proc/sys/kernel/random/boot_id', commands[-1])
        self.assertEqual(set(records), {'metadata', 'fdt', 'kernel_config', 'boot_id_after'})

    def test_framing_preserves_trailing_newlines_and_failed_read_status(self):
        probes = {'architecture': "printf 'aarch64\\n'", 'identity': 'exit 7'}
        with patch.object(transports, 'TEXT_PROBES', probes):
            script = transports.batch_script()
            result = subprocess.run(['/bin/sh'], input=script, capture_output=True, check=True)
            decoded = transports.decode_batch(result.stdout, expected=probes)
        self.assertEqual(decoded['architecture']['value'], 'aarch64\n')
        self.assertEqual(decoded['identity']['returncode'], 7)

    def test_failed_metadata_does_not_discard_independent_hardware_tables(self):
        responses = [{'data': data, 'status': 'ok', 'returncode': 0} for data in
                     (b'bad-frames', tree_fixture(), gzip.compress(b'CONFIG_ARM64=y\n'), b'new-boot\n')]
        with patch.object(transports.shutil, 'which', return_value='/installed/adb'), \
             patch.object(transports, 'Adb', return_value=Namespace(prefix=['/installed/adb', '-s', 'selected-usb'])), \
             patch.object(transports, 'bounded', side_effect=responses):
            records = transports.capture('adb-usb', 'selected-usb')
        self.assertEqual(records['metadata']['status'], 'failed')
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            capture = bundle.create('adb-usb', records, root/'capture', cache=root/'cache')
            report = lab.assemble(capture)
        self.assertEqual(len(report['coverage']), 13)
        self.assertTrue(report['observations']['device_tree']['controllers'])
        self.assertEqual(report['observations']['kernel_configuration']['enabled_features'], {'CONFIG_ARM64': 'y'})
        self.assertFalse(report['observations']['same_boot_observed'])
        self.assertFalse(report['installation_ready'])


class ChecksAndTrials(unittest.TestCase):
    def args(self, directory, device='unknown-board'):
        return Namespace(device=device, image=Path('image.img'), snapshot=Path('originals'),
                         bootloader_image=Path('firmware.img'), output=directory, serial='selected-usb')

    def test_unknown_board_never_executes_a_check_or_native_trial(self):
        with tempfile.TemporaryDirectory() as folder:
            args = self.args(Path(folder) / 'checks')
            with patch.object(lab_checks, 'bounded') as execute:
                self.assertFalse(lab_checks.run(args)); execute.assert_not_called()
            with patch.object(lab_trial, 'check') as check, patch.object(lab_trial.os, 'execv') as execute:
                with self.assertRaisesRegex(ValueError, 'not implemented'): lab_trial.run(args)
                check.assert_not_called(); execute.assert_not_called()

    def test_failed_or_malformed_offline_check_cannot_authorize_a_trial(self):
        for response in (b'[]', b'not-json', json.dumps({
                'kind': 'ogen-native-image-check-batch', 'device': 'mt6763-tablet',
                'device_mutations': False, 'installation_ready': False,
                'all_checks_passed': True, 'checks': [{'passed': False}]}).encode()):
            with self.subTest(response=response), tempfile.TemporaryDirectory() as folder:
                args = self.args(Path(folder) / 'checks', 'mt6763-tablet')
                with patch.object(lab_checks, 'bounded', return_value={'status': 'ok', 'data': response}), \
                     patch.object(lab_checks,'bindings',return_value={'inputs':{},'tool_sources_sha256':'bound'}):
                    self.assertFalse(lab_checks.run(args))
        with patch.object(lab_trial, 'check', return_value=False), patch.object(lab_trial.os, 'execv') as execute:
            with self.assertRaisesRegex(ValueError, 'Offline acceptance failed'):
                lab_trial.run(self.args(None, 'mt6763-tablet'))
            execute.assert_not_called()

    def test_trial_dispatches_only_the_registered_workflow_after_acceptance(self):
        args = self.args(None, 'mt6763-tablet')
        with patch.object(lab_trial, 'check', return_value=True), patch.object(lab_trial, 'host_tools'), \
             patch.object(lab_trial.os, 'execv') as execute:
            lab_trial.run(args)
        command = execute.call_args.args[1]
        self.assertEqual(command[1], str(ADAPTERS[args.device].native_entry))
        self.assertIn('--core-preview', command)
        self.assertIn('--return-timeout', command)
        self.assertEqual(command[-2:], ['--serial', 'selected-usb'])

    def test_physical_return_timeout_is_bounded_and_cannot_reach_usb_when_invalid(self):
        import argparse
        parser=argparse.ArgumentParser();lab_trial.arguments(parser)
        for value in [60,600,1800]:self.assertEqual(lab_trial.return_timeout(str(value)),value)
        for value in [0,59,1801]:
            args=self.args(None,'mt6763-tablet');args.return_timeout=value
            with patch.object(lab_trial,'check') as check,patch.object(lab_trial.os,'execv') as execute:
                with self.assertRaises(argparse.ArgumentTypeError):lab_trial.run(args)
                check.assert_not_called();execute.assert_not_called()

    def test_native_collector_preserves_a_grouped_session_beyond_the_old_limit(self):
        from device_support import recovery_trial
        from device_support.probe_session import MAX_TRACE_RECORDS
        line = b'OGEN_BOOT_V1 id=00050001 stage=00000001 a=0000000000000000 b=0000000000000000\n'
        adb = Namespace(prefix=['/installed/adb', '-s', 'selected-usb'])
        with patch.object(recovery_trial, 'checked_shell', return_value='console-ramoops-0'), \
             patch.object(recovery_trial.subprocess, 'run', return_value=Namespace(returncode=0, stdout=line*64)):
            self.assertEqual(len(recovery_trial.trace_records(adb)), 64)
        with patch.object(recovery_trial, 'checked_shell', return_value='console-ramoops-0'), \
             patch.object(recovery_trial.subprocess, 'run', return_value=Namespace(returncode=0, stdout=line*(MAX_TRACE_RECORDS+1))):
            with self.assertRaisesRegex(ValueError, 'silently truncated'):
                recovery_trial.trace_records(adb)

    def test_cached_checks_require_exact_inputs_checker_sources_and_complete_suite(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);board=root/'devices/board';board.mkdir(parents=True)
            (board/'checks.py').write_text('trusted checker source')
            snapshot=root/'snapshot';snapshot.mkdir();(snapshot/'boot.img').write_bytes(b'original')
            image=root/'image.img';image.write_bytes(b'native');image.with_suffix('.json').write_text('{}')
            bootloader=root/'lk.img';bootloader.write_bytes(b'original-bootloader')
            adapter=replace(ADAPTERS['mt6763-tablet'],offline_entry=board/'checks.py',
                            snapshot_files=('boot.img',),offline_checks=frozenset({'complete-suite'}))
            for relative in adapter.offline_data_files:
                fixture=board/relative;fixture.parent.mkdir(parents=True,exist_ok=True)
                fixture.write_text('exact reference trace')
            args=Namespace(device='mt6763-tablet',image=image,snapshot=snapshot,bootloader_image=bootloader)
            with patch.object(lab_checks,'ROOT',root),patch.object(lab_checks,'ADAPTERS',{'mt6763-tablet':adapter}):
                report={'schema':1,'kind':'ogen-native-image-check-batch','device':args.device,
                        'all_checks_passed':True,'device_mutations':False,'installation_ready':False,
                        'checks':[{'id':'complete-suite','passed':True}],
                        'input_stability_verified':True,'checked_binding':lab_checks.bindings(args)}
                path=root/'accepted.json';path.write_text(json.dumps(report))
                lab_checks.require_checks(path,args)
                image.write_bytes(b'changed-native')
                with self.assertRaises(ValueError):lab_checks.require_checks(path,args)
                image.write_bytes(b'native');(board/'checks.py').write_text('updated checker source')
                with self.assertRaises(ValueError):lab_checks.require_checks(path,args)
                (board/'checks.py').write_text('trusted checker source')
                for relative in adapter.offline_data_files:
                    (board/relative).write_text('changed reference trace')
                    with self.assertRaises(ValueError):lab_checks.require_checks(path,args)
                    (board/relative).write_text('exact reference trace')
                path.write_text(json.dumps(dict(report,checks=[])))
                with self.assertRaises(ValueError):lab_checks.require_checks(path,args)

    def test_declared_write_scope_adds_checks_and_never_removes_read_acceptance(self):
        with tempfile.TemporaryDirectory() as folder:
            image=Path(folder)/'image.img';metadata=image.with_suffix('.json');args=Namespace(image=image)
            adapter=ADAPTERS['mt6763-tablet']
            metadata.write_text('{}')
            self.assertEqual(lab_checks.checks_for(args,adapter),adapter.offline_checks)
            metadata.write_text('{"storage_write_probe":true}')
            self.assertEqual(lab_checks.checks_for(args,adapter),adapter.offline_checks|adapter.write_offline_checks)
            self.assertGreater(len(lab_checks.checks_for(args,adapter)),len(adapter.offline_checks))


class KernelConfiguration(unittest.TestCase):
    def test_config_is_advisory_and_does_not_export_strings(self):
        result = kernel_config.inspect(gzip.compress(b'CONFIG_ARM64=y\nCONFIG_I2C=m\nCONFIG_CMDLINE="private-value"\n'))
        self.assertEqual(result['enabled_features'], {'CONFIG_ARM64': 'y', 'CONFIG_I2C': 'm'})
        self.assertFalse(result['hardware_verified'])
        self.assertNotIn('private-value', json.dumps(result))

    def test_invalid_truncated_trailing_and_excessive_decompression_are_rejected(self):
        valid = gzip.compress(b'CONFIG_ARM64=y\n')
        for data in (b'not-gzip', valid[:-1], valid+b'extra', gzip.compress(b'x'*(kernel_config.MAX_TEXT+1)),
                     gzip.compress(b'CONFIG_ARM64=y\nCONFIG_ARM64=m\n')):
            with self.subTest(size=len(data)), self.assertRaises(ValueError):
                kernel_config.inspect(data)


class NativeDependencyFindings(unittest.TestCase):
    def test_installed_os_power_never_substitutes_for_native_entry_state(self):
        self.assertEqual(lab_findings.peripheral({'id':'touch','source':'installed-os','power_ready':True})[0]['code'],
                         'native-source-required')
        findings=lab_findings.peripheral({'id':'touch','source':'fresh-native-session','power_ready':False,
                                         'pinmux_ready':True,'bus_error':6})
        self.assertEqual({x['code'] for x in findings},{'peripheral-unpowered','peripheral-bus-error'})
        self.assertTrue(all(x['automatic_action'] is False for x in findings))

    def test_running_transport_directs_work_to_calibration_instead_of_more_bus_reboots(self):
        findings=lab_findings.peripheral({'id':'touch','source':'fresh-native-session','power_ready':True,
            'pinmux_ready':True,'bus_error':0,'firmware_ready':True,'frames_observed':True,
            'contacts_observed':True,'ui_integrated':False})
        self.assertEqual([x['code'] for x in findings],['input-calibration-and-hal-required'])
        self.assertEqual(lab_findings.peripheral({'id':'touch','source':'fresh-native-session'}),[])

    def test_automatic_measurement_without_touch_does_not_request_a_new_calibration(self):
        data={'id':'touch','source':'fresh-native-session','frames_observed':True,
              'contacts_observed':False,'calibration_ready':True,'ui_integrated':False}
        self.assertEqual([f['code'] for f in lab_findings.peripheral(data)],['input-not-sampled'])
        data['calibration_ready']=False
        self.assertEqual([f['code'] for f in lab_findings.peripheral(data)],['contact-sampling-required'])

class MmcConfigurationDiscovery(unittest.TestCase):
    def test_all_readable_card_configurations_are_bounded_and_missing_is_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            command=transports.mmc_debug_command('ext_csd').replace('/sys/kernel/debug',str(root))
            self.assertNotEqual(subprocess.run(['sh','-c',command],capture_output=True,timeout=3).returncode,0)
            for index in range(6):
                path=root/f'mmc{index}'/'mmc0:0001';path.mkdir(parents=True)
                (path/'ext_csd').write_text('01'*512+'\n')
            result=subprocess.run(['sh','-c',command],capture_output=True,timeout=3)
            self.assertEqual(result.returncode,0)
            self.assertEqual(result.stdout.count(b'01'*512),4)
            self.assertLess(len(result.stdout),transports.TEXT_LIMITS['mmc_card_config'])
        with self.assertRaises(ValueError):transports.mmc_debug_command('ext_csd; reboot')

if __name__=='__main__':unittest.main()

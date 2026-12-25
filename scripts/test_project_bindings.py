import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'devices'))
from support import project_bindings


class ProjectBindingsTests(unittest.TestCase):
    def test_public_bytes_are_hashed_without_workstation_paths(self):
        self.assertEqual(project_bindings.identity(None), [])
        with tempfile.TemporaryDirectory(prefix='ogen-bindings-') as temporary:
            folder = Path(temporary)
            root = folder / 'ca.der'
            root.write_bytes((ROOT / 'crates/network/tests/fixtures/ca.der').read_bytes())
            config = folder / 'deployment.json'
            item = dict(host='Industrial.Example', port=443, ip='192.0.2.2', ca='ca.der', allow_cleartext=False)
            config.write_text(json.dumps(dict(schema=1, bindings=[item])))
            identity = project_bindings.identity(config)
            before = project_bindings.fingerprint(config)
            self.assertEqual(identity[0]['host'], 'industrial.example')
            self.assertNotIn(str(folder), json.dumps(identity))
            root.write_bytes(root.read_bytes() + b'changed fixture')
            self.assertNotEqual(project_bindings.identity(config), identity)
            self.assertNotEqual(project_bindings.fingerprint(config), before)

    def test_invalid_ambiguous_or_secret_configuration_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix='ogen-bindings-') as temporary:
            folder = Path(temporary)
            config = folder / 'deployment.json'
            valid = dict(host='industrial.example', port=443, ip='192.0.2.2', allow_cleartext=True)
            for field, value in [('host', 'bad/host'), ('port', 0), ('ip', '224.0.0.1'), ('ip', '0.1.2.3'), ('token', 'forbidden'), ('allow_cleartext', False)]:
                config.write_text(json.dumps(dict(schema=1, bindings=[{**valid, field: value}])))
                with self.assertRaises(ValueError):
                    project_bindings.identity(config)
            config.write_text(json.dumps(dict(schema=1, bindings=[valid, valid])))
            with self.assertRaises(ValueError):
                project_bindings.identity(config)

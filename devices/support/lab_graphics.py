"""Offline GPU qualification plan. No hardware mutation or implied bootability."""
import json
import os
import subprocess
import sys
from pathlib import Path
from .discovery import analysis, bundle, dtb, graphics
from .catalog import load
from .lab_adapters import ADAPTERS

def arguments(parser):
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--bundle', type=Path)
    source.add_argument('--dtb', type=Path, help='saved DTB, never live /dev/mem')
    parser.add_argument('--device')
    parser.add_argument('--renderer-claim', default='', help='optional untrusted installed-OS model string')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--snapshot', type=Path, help='optional saved originals for a registered board GPU access audit; no USB')

def run(args):
    if args.device: load(args.device)
    if args.bundle:
        analyzed = analysis.analyze(args.bundle)
        data = analyzed['observations'].get('graphics', graphics.inventory(analyzed['observations']))
        binding = analyzed['survey_manifest_sha256']
    else:
        raw = bundle.read(args.dtb, dtb.MAX_BYTES)
        facts = {'device_tree': analysis.tree_inventory(dtb.parse(raw))}
        data = graphics.inventory(facts, args.renderer_claim)
        binding = bundle.sha256(raw)
    adapter = ADAPTERS.get(args.device)
    data['native_tests'] = graphics.test_plan(adapter.native_tests if adapter else ())
    report = {'schema': 1, 'kind': 'ogen-graphics-qualification', 'device': args.device,
              'source_sha256': binding, 'device_mutations': False, 'hardware_authenticated': False,
              'graphics': data, 'batch': graphics.ready_batch(data['native_tests']),
              'next': 'Qualify GPU power/MMIO access, then measure native ID; preserve the CPU backend'}
    if args.snapshot:
        if adapter is None or adapter.graphics_entry is None:
            raise ValueError('No registered offline GPU audit for this device')
        result = subprocess.run([sys.executable, str(adapter.graphics_entry), '--snapshot', str(args.snapshot.resolve())],
                                check=True, capture_output=True, text=True, timeout=30)
        if len(result.stdout) > 65536: raise ValueError('GPU audit report exceeds its bound')
        report['board_access_audit'] = json.loads(result.stdout)
    encoded = json.dumps(report, indent=2, ensure_ascii=False) + '\n'
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        descriptor = os.open(args.output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(descriptor, 'w') as output: output.write(encoded)
    print(encoded)
    return report

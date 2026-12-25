"""Shared ObjectStore fault injection on synthetic RAM disks only."""
import subprocess

CASES = (
    'abandoned_writes_compaction_and_payload_corruption',
    'corrupt_or_nonempty_devices_are_never_implicitly_formatted',
    'final_barrier_failure_poisoning_prevents_a_later_success_and_preserves_committed_data',
    'interrupted_transactions_never_expose_half_an_installation',
)


def run(root):
    result = subprocess.run(
        ['cargo', 'test', '--offline', '--locked', '-p', 'gen-storage', '--test', 'power_loss'],
        cwd=root, capture_output=True, check=True, timeout=120,
    )
    output = result.stdout.decode('utf-8', errors='strict')
    expected = {f'test {name} ... ok' for name in CASES}
    observed = {line for line in output.splitlines() if line.startswith('test ') and ' ... ' in line}
    if (observed != expected
            or 'test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;' not in output):
        raise ValueError('Complete unfiltered ObjectStore fault injection required')
    return {'schema': 1, 'cases': list(CASES), 'executed': len(CASES),
            'storage': 'synthetic-ram-disk', 'transaction_cut_points': 135,
            'implicit_format_allowed': False, 'device_mutations': False,
            'physical_power_loss_tested': False}

"""Offline headless boot/power contracts. No USB or physical charging claim."""
import subprocess
import port


def run():
    for command, expected in (
        (['cargo', 'test', *port.kit_arguments(), '--test', 'boot_charge'], 1),
        (['cargo', 'test', '--offline', '--locked', '-p', 'gen-system',
          '--test', 'charging'], 3),
    ):
        result = subprocess.run(command, cwd=port.ROOT, capture_output=True,
                                check=True, timeout=120)
        if f'test result: ok. {expected} passed; 0 failed; 0 ignored;'.encode() not in result.stdout:
            raise ValueError('Complete headless power policy coverage required')
    return {'atag_bytes': [12, 16], 'charge_modes': [8, 9], 'system_modes': [0],
            'unknown_mode_rejected': True, 'policy_bytes_max': 40,
            'telemetry_grace_us': 3_000_000, 'disconnect_confirmation_us': 500_000,
            'resumes_private_session': False, 'device_mutations': False,
            'hardware_tested': False}

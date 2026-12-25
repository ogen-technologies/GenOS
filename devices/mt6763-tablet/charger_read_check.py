"""Offline model acceptance for this board's fixed, selector-only I2C reader."""
from pathlib import Path
import re
import subprocess

BOARD = Path(__file__).resolve().parent


def run():
    command = ['cargo', 'test', '--offline', '--locked', '--manifest-path',
               str(BOARD / 'port/Cargo.toml')]
    expected = {'i2c': 5, 'i2c_charger': 5, 'charger_observation': 5}
    for suite in expected:
        command.extend(('--test', suite))
    try:
        result = subprocess.run(command, capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Bounded charger read models failed or exceeded their deadline') from error
    counts = re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;', result.stdout)
    if sorted(map(int, counts)) != sorted(expected.values()):
        raise ValueError('Complete charger read and existing touch model coverage required')
    return {'schema': 1, 'model_cases': sum(expected.values()), 'suites': expected,
            'selector_reads_per_snapshot': 9, 'transaction_deadline_us': 20_000,
            'transaction_poll_limit': 4096, 'controller_irq_enabled': False,
            'dma_enabled': False, 'charger_settings_written': False,
            'clock_or_pin_writes': False, 'device_mutations': False,
            'native_hardware_tested': False, 'native_charging_qualified': False}

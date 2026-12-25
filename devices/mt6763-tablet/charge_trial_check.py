"""Bounded charge owner, stable snapshot and policy-only FIFO write checks."""
import re
import subprocess
import port


def run(snapshot):
    import i2c_check
    oracle = i2c_check.run(snapshot)
    if not any(row['id'] == 'charger-policy-disable-write' for row in oracle['results']):
        raise ValueError('Exact original charger write ABI required')
    suites = {'eta6963': 7, 'charge_snapshot': 2, 'i2c_charge_write': 3, 'charge_service': 7,
              'charge_resident': 4}
    command = ['cargo', 'test', *port.kit_arguments()]
    for suite in suites:
        command += ['--test', suite]
    try:
        result = subprocess.run(command, capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Charge owner models failed or exceeded their deadline') from error
    counts = re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;', result.stdout)
    if sorted(map(int, counts)) != sorted(suites.values()):
        raise ValueError('Complete charge control model coverage required')
    return {'schema': 1, 'suites': suites, 'write_abi': oracle, 'transaction_us': 20000, 'snapshot_ms': 1000,
            'sensor_max_age_ms': 2000, 'input_limit_ma': 500, 'charge_current_ma': 240,
            'charge_voltage_mv': 4200, 'watchdog_seconds': 40, 'feed_interval_seconds': 10,
            'sample_count': 13, 'native_charging_qualified': False, 'device_mutations': False}

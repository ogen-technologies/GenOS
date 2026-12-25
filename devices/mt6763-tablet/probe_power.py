"""T40-owned probe admission, separate from emergency BOOT restoration.

LK getvars are observations, not a fresh fuel-gauge measurement. The 3.7 V
reserve is a conservative laboratory policy for this single-cell board, not
a percentage, a charger driver or permission to bypass LK's own power guard.
No policy, USB write, sleep or retry is performed by this module.
"""
import re
import subprocess

from device_support.fastboot import FastbootError

MIN_PROBE_MV = 3700
# Resident metrology/charger operating ceiling, also enforced by Sensors in
# port/src/eta6963.rs. This is stricter than transport plausibility below.
MAX_RESIDENT_MV = 4250
# Existing transport plausibility bounds, NOT cell ratings or safe charge limits.
SENSOR_PLAUSIBLE_MIN_MV = 2500
SENSOR_PLAUSIBLE_MAX_MV = 4500


class PowerPreflightError(RuntimeError):
    pass


def observe(transport):
    observation = {'schema': 1, 'policy': 't40-owned-probe-v1',
        'source': 'fastboot-getvar', 'fresh_measurement_confirmed': False,
        'voltage_semantics': 'cached-at-fastboot-initialization',
        'soc_ok_semantics': 'literal-yes-not-a-health-measurement',
        'minimum_probe_mv': MIN_PROBE_MV, 'voltage_mv': None,
        'reported_soc_ok': None, 'probe_admitted': False}
    try:
        voltage = transport.getvar('battery-voltage')
        soc = transport.getvar('battery-soc-ok')
    except (FastbootError, OSError, subprocess.TimeoutExpired):
        return {**observation, 'reason': 'battery-observation-unavailable'}
    if (not isinstance(voltage, str) or not re.fullmatch(r'[0-9]{4}mV', voltage)
            or not SENSOR_PLAUSIBLE_MIN_MV <= int(voltage[:-2]) <= SENSOR_PLAUSIBLE_MAX_MV
            or soc not in ('yes', 'no')):
        return {**observation, 'reason': 'invalid-battery-observation'}
    admitted = int(voltage[:-2]) >= MIN_PROBE_MV and soc == 'yes'
    return {**observation, 'voltage_mv': int(voltage[:-2]), 'reported_soc_ok': soc == 'yes',
        'probe_admitted': admitted, 'reason': 'reserve-reported' if admitted else 'charge-required'}


def require(journal, transport, session):
    observation = {**observe(transport), 'diagnostic_session': session}
    journal.event(journal.data['phase'], probe_power_observation=observation)
    if not observation['probe_admitted']:
        raise PowerPreflightError('Charge before a native probe: ' + observation['reason']
            + f"; reported voltage={observation['voltage_mv']} mV, reserve={MIN_PROBE_MV} mV. "
            + 'No diagnostic write or reboot authorized; battery-soc-ok alone is insufficient.')
    return observation


def refused(error):
    """Suppress an immediate repeat write; never infer BOOT contents from this.

    Even this specific refusal leaves the journal's restoration intent pending.
    Other errors retain the existing one-shot exact-OGEN recovery path.
    """
    return (isinstance(error, FastbootError)
            and "remote: 'low power, need battery charging.'" in str(error))

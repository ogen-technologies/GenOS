"""Board-local interpretation of the bounded reference charger log.

ETA6963 v1.7, REG04/05/08/0B and VREG accuracy at 4.200 V. This is
reported firmware state, not authenticated I2C or proof of native protections.
Never programs the charger or substitutes a guessed ADC calibration.
"""
REGULATION_UV = 4_200_000
# Datasheet +/-0.5% at the CHARGER, not accuracy of the separate PMIC ADC.
# Report a discrepancy; never use this number as an ADC/cell protection limit.
REGULATION_SPEC_MAX_UV = 4_221_000
FULL_MIN_UV = 4_000_000
FULL_MAX_ABS_CURRENT_UA = 50_000
MAX_VOLTAGE_CHANGE_UV = 100_000


def reported_state(parsed):
    """Require three recent matching, supported active/terminated snapshots.

    Captures are at least ten seconds apart. Ages below ten seconds ensure the three
    groups were refreshed, rather than reusing one old successful log group.
    The saved driver's ignored I2C failures still preclude fault qualification.
    """
    if parsed.get('charger_log_source') != 'retained-kernel-cached-register-log':
        return None
    logs=parsed.get('charger_log')
    if not isinstance(logs,list) or len(logs)!=3:
        return None
    fields=('identity','voltage','status','control','timer','age_ms','stage','result')
    state=None
    for log in logs:
        if not isinstance(log,dict) or any(type(log.get(k)) is not int for k in fields):
            return None
        # Observed revision0, CV=4.200 V, termination enabled, no OTG,
        # power good, fast charge or termination, no thermal regulation/floor.
        # REG05=0x81 keeps the same termination/JEITA/watchdog/timer-enable
        # bits as the earlier 0x87. Only CHG_TIMER/TREG become 5h/90C instead
        # of 10h/110C (ETA6963 v1.7 table 10). This is reference firmware
        # state, not a native protection qualification: EN_TIMER is still 0.
        # No other charge setting or revision is inferred from a bit mask.
        if (tuple(log[k] for k in ('identity','voltage','control')) != (0x3c,0x59,0x1b)
                or log['timer'] not in (0x81,0x87)):
            return None
        mode={0xb4:'active-reference-charge',0xbc:'terminated-reference-charge'}.get(log['status'])
        if mode is None or (state is not None and state!=mode):
            return None
        state=mode
        if not 0<=log['age_ms']<10_000 or (log['stage'],log['result'])!=(9,0):
            return None
    return state


def terminated(parsed):
    return reported_state(parsed)=='terminated-reference-charge'

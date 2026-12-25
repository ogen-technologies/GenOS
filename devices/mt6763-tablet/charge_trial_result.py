"""Decode the short charger-control trial, never a permanent power admission."""
HZ = 13_000_000


def summarize(stages, matched):
    if matched is not True or 0x400 not in stages:
        return None
    def pair(tag):
        v = stages.get(tag)
        return v if isinstance(v, (list, tuple)) and len(v) == 2 and all(type(n) is int and 0 <= n < 1 << 64 for n in v) else None
    def unpack(value, count):
        return [(value >> (8 * i)) & 255 for i in range(count)]
    head, initial, final, counts, error, elapsed, grant = (pair(t) for t in range(0x400, 0x407))
    version = head[0] if head else None
    valid = bool(head and counts and error and elapsed and grant and version in (1,2) and head[1] == 13
                 and counts[0] <= 127 and counts[1] <= 13 and 0 <= error[1] <= 12
                 and elapsed[0] < 20 * HZ and elapsed[1] == 0 and tuple(grant) == (0, 0))
    raw = unpack(initial[0], 8) + unpack(initial[1], 4) if initial else None
    if initial and (initial[1] >= 1 << 40 or raw[11] != 0x3c):
        valid = False
    rows = []
    healthy = True
    configured = None
    if raw:
        configured = [raw[0] & ~31 | 4, raw[1], raw[2] & ~63 | 4, 0, 0x58, 0x99,
                      raw[6] & 0x30 | 0x46, raw[7] & 15]
    for index in range(13):
        values = [pair(0x420 + index * 4 + k) for k in range(4)]
        if not counts or index >= counts[1]:
            if any(v is not None for v in values):
                valid = False
            continue
        if not all(v is not None for v in values):
            valid = False
            continue
        adc, converted, chip, gauge = values
        v, ntc, supply, current = [(adc[0] >> (16 * i)) & 0xffff for i in range(4)]
        ua = converted[0] if converted[0] < 1 << 63 else converted[0] - (1 << 64)
        temperature = converted[1] if converted[1] < 1 << 63 else converted[1] - (1 << 64)
        magnitude = current if current < 0x8000 else current ^ 0xffff
        expected = (magnitude * 314331 // 100000) * 930 // 1000 * 100
        if current >= 0x8000:
            expected = -expected
        if (not v & 0x8000 or ntc & 0xf000 != 0x8000 or supply & 0xf000 != 0x8000
                or ua != expected or max(gauge) > 65535 or gauge[0] != gauge[1] or gauge[0] & 0x800f
                or chip[1] >= 1 << 40 or not 0 < adc[1] <= (elapsed[0] if elapsed else 0)
                or rows and adc[1] <= rows[-1]['elapsed_ticks']):
            valid = False
        registers = unpack(chip[0], 8) + unpack(chip[1], 4)
        voltage = (v & 0x7fff) * 5400 // 32768
        reference_supply = (supply & 0xfff) * 3600 // 4096
        expect = list(configured) if configured else []
        if index and expect:
            expect[1] |= 0x10
        status, fault, input_status, identity = registers[8:]
        healthy &= bool(registers[:8] == expect and identity == 0x3c
                        and 3700 <= voltage <= 4250 and 2500 <= reference_supply <= 3000
                        and -2_000_000 <= ua <= 600_000
                        and (6 if index else 10) <= temperature <= (44 if index else 40)
                        and status & 4 and status >> 5 in (1, 2, 3, 5, 6) and not status & 2
                        and fault == 0 and chip[1] >> 32 == 0 and input_status & 0x84 == 0x80)
        rows.append({'index': index, 'voltage_reference_mv': voltage,
                     'thermistor_reference_mv': (ntc & 0xfff) * 3600 // 4096,
                     'thermistor_supply_reference_mv': reference_supply, 'current_reference_ua': ua,
                     'temperature_reference_c': temperature, 'registers': registers,
                     'elapsed_ticks': adc[1], 'latched_fault': chip[1] >> 32})
    restored = bool(initial and final and final[0] == initial[0] and not (final[0] >> 8) & 0x10
                    and final[1] < 1 << 32 and final[1] >> 24 == 0x3c)
    service = None
    if version == 2:
        work, dark, busy = (pair(t) for t in (0x407,0x408,0x409))
        service_ok = bool(work and dark and busy and elapsed and len(rows)==13
                          and 0 < work[0] <= 54096 and 0 < work[1] <= 50000
                          and rows[6]['elapsed_ticks'] <= dark[0] < rows[7]['elapsed_ticks']
                          and rows[-1]['elapsed_ticks'] < dark[1] <= elapsed[0]
                          and dark[1]-dark[0] >= 5*HZ and busy[0] <= elapsed[0] and busy[1] == 1)
        service = {'verified':service_ok, 'polls':work[0] if work else None,
                   'waits':work[1] if work else None, 'busy_ticks':busy[0] if busy else None,
                   'backlight_restored':bool(busy and busy[1]==1),
                   'dark_ticks':dark[1]-dark[0] if dark and dark[1]>=dark[0] else None}
        if error and error[1]==0 and not service_ok: valid=False
    passed = bool(valid and healthy and restored and tuple(counts) == (127, 13)
                  and tuple(error) == (5, 0) and len(rows) == 13
                  and rows[-1]['elapsed_ticks'] - rows[0]['elapsed_ticks'] >= 12 * HZ
                  and (version==1 or service['verified']))
    if error and error[1] == 0 and not passed:
        valid = False
    def balance(samples):
        if not samples: return None
        values=[s['current_reference_ua'] for s in samples]
        return {'minimum_ua':min(values),'maximum_ua':max(values),'mean_ua':sum(values)//len(values),
                'net_charge_observed':all(v>10000 for v in values),
                'net_discharge_observed':all(v < -10000 for v in values)}
    return {'schema': 1, 'kind': 'native-bounded-charge-control', 'status_consistent': valid,
            'version':version, 'deferred_service':service,
            'awake_current':balance(rows[1:7]), 'dark_current':balance(rows[7:]) if version==2 else None,
            'control_verified': passed, 'settings_written': bool(counts and counts[0] & 1),
            'enable_readback': bool(counts and counts[0] & 2),
            'watchdog_feed_readback': bool(counts and counts[0] & 4),
            'disabled_preimages_restored': restored and bool(counts and counts[0] & 24 == 24),
            'controller_restored': bool(counts and counts[0] & 32),
            'clocks_unchanged': bool(counts and counts[0] & 64),
            'phase': error[0] if error else None, 'error': error[1] if error else None,
            'samples': rows, 'initial_registers': raw, 'elapsed_ticks': elapsed[0] if elapsed else None,
            'timer_hz': HZ, 'native_charging_qualified': False, 'native_protections_qualified': False,
            'installation_admitted': False, 'user_volume_available': False}

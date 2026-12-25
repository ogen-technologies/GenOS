"""Decode isolated native charger reads; never infer charging or protection.

The USB envelope/unit/session are checked by the ordinary owned-probe runner.
Raw bytes describe controller registers, not effective cell current or safety.
"""


def summarize(stages, matched):
    if matched is not True or 0x390 not in stages:
        return None

    def pair(tag):
        value = stages.get(tag)
        return (value if isinstance(value, (tuple, list)) and len(value) == 2
                and all(type(n) is int and 0 <= n < 1 << 64 for n in value) else None)

    header, inherited, entered, data, outcome, grant = (pair(tag) for tag in range(0x390, 0x396))
    complete = all(value is not None for value in (header, inherited, data, outcome, grant))
    valid = bool(complete and tuple(header) in ((1, 9),(2, 9))
                 and max(inherited) < 1 << 32 and data[0] < 1 << 48 and data[1] <= 7
                 and outcome[0] in (0, 1, 2, *range(0x100, 0x107))
                 and 0 < outcome[1] < 13_000_000 * 20 and tuple(grant) == (0, 0))
    if valid:
        eligible = (inherited[0] >> 4 & 7 == 1 and inherited[0] >> 16 & 7 == 1
                    and inherited[1] != 0xffffffff and inherited[1] & 0x600000 == 0)
        valid = bool((outcome[0] in (1, 2) and entered is None and tuple(data) == (0, 0)
                      and not eligible)
                     or (outcome[0] not in (1, 2) and eligible and entered is not None
                         and tuple(entered) == (0x600000, inherited[1])))
    values = tuple((data[0] >> (8 * i)) & 255 for i in range(6)) if valid else None
    initial={tag:pair(tag)for tag in range(0x396,0x39b)}
    phase,last_read,restored,fault=pair(0x39b),pair(0x39c),pair(0x39d),pair(0x39e)
    initial_complete=all(value is not None for value in initial.values())
    initial_consistent=bool(initial_complete and all(max(value)<1<<16 for tag,value in initial.items()if tag!=0x39a)
                            and initial[0x39a][0]<1<<32 and initial[0x39a][1]<1<<16)
    adoptable=bool(initial_consistent and initial[0x396][0]&1==0 and initial[0x396][0]&~3==0
                   and initial[0x396][1]&~0xff==0
                   and initial[0x397][0]!=0xffff and initial[0x397][0]&4==0
                   and initial[0x39a][0]&0xc0==0xc0 and initial[0x39a][1]==0)
    if valid and header[0]==2:
        valid=bool(all(tag not in stages or value is not None for tag,value in initial.items())
                   and (not data[1]&1 or adoptable))
    if valid:
        selectors=(0,1,4,5,8,11)
        valid=bool((0x39b not in stages or phase is not None and phase[0] in (1,2,3,5)
                    and (phase[1] in selectors if phase[0]==3 else phase[1]==0))
                   and (0x39c not in stages or last_read is not None and last_read[0] in selectors and last_read[1]<=255)
                   and (0x39d not in stages or restored is not None and restored[0]==1 and restored[1]<=1)
                   and (0x39e not in stages or fault is not None and max(fault)<=0xffff))
    passed = bool(valid and outcome[0] == 0 and data[1] == 7 and values[0] not in (0, 255)
                  and (header[0]==1 or adoptable))
    return {'schema': 1, 'kind': 'native-read-only-charger-observation',
            'status_consistent': valid, 'register_reads_verified': passed,
            'identity_raw': values[0] if values else None,
            'input_raw': values[1] if values else None,
            'control_raw': values[2] if values else None,
            'regulation_raw': values[3] if values else None,
            'timer_raw': values[4] if values else None,
            'status_raw': values[5] if values else None,
            'snapshot_stable': bool(valid and data[1] & 1),
            'controller_restored': bool(valid and data[1] & 2),
            'clocks_unchanged': bool(valid and data[1] & 4),
            'inherited_pinmux': inherited[0] if valid else None,
            'inherited_clock_status': inherited[1] if valid else None,
            'result_version':header[0] if complete else None,
            'inherited_controller_start':initial[0x396][0] if initial_consistent else None,
            'inherited_controller_irq_mask':initial[0x396][1] if initial_consistent else None,
            'inherited_controller_control':initial[0x397][0] if initial_consistent else None,
            'inherited_controller_irq_status':initial[0x397][1] if initial_consistent else None,
            'inherited_controller_timing':initial[0x398][0] if initial_consistent else None,
            'inherited_controller_clock_divider':initial[0x398][1] if initial_consistent else None,
            'inherited_controller_transfer_length':initial[0x399][0] if initial_consistent else None,
            'inherited_controller_transfer_count':initial[0x399][1] if initial_consistent else None,
            'inherited_daif':initial[0x39a][0] if initial_consistent else None,
            'inherited_controller_reset':initial[0x39a][1] if initial_consistent else None,
            'cold_controller_state_admissible':adoptable,
            'cold_controller_adoption_verified':bool(valid and data[1]&1 and adoptable),
            'phase':phase[0] if phase else None,
            'selected_register':phase[1] if phase and phase[0]==3 else None,
            'last_completed_register':last_read[0] if last_read else None,
            'last_completed_value':last_read[1] if last_read else None,
            'restore_attempted':bool(restored and restored[0]==1),
            'transfer_fault_status':fault[0] if fault else None,
            'transfer_fault_start':fault[1] if fault else None,
            'error': outcome[0] if valid else None,
            'elapsed_ticks': outcome[1] if valid else None, 'timer_hz': 13_000_000,
            'charger_settings_written': False, 'native_charging_qualified': False,
            'native_protections_qualified': False, 'chip_variant_qualified': False,
            'effective_cell_current_ua': None, 'installation_admitted': False,
            'hardware_authenticated': False, 'user_volume_available': False}

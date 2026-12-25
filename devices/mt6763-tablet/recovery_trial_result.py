"""Independent return observations; a transmitted intention is not a reset."""
OBSERVATIONS = ('recovery-without-intervention', 'not-recovery', 'intervened', 'uncertain')


def prepared(stages, matched, runtime):
    if matched is not True or not isinstance(runtime,dict) or runtime.get('runtime_verified') is not True:
        return False
    guard=runtime.get('recovery_guard')
    if not isinstance(guard,dict) or guard.get('owned_latch_cycle_verified') is not True:
        return False
    mode_length=stages.get(0x4e3); status=stages.get(0x4e4)
    if any(not isinstance(v,(tuple,list)) or len(v)!=2 or
           any(type(n)is not int or not 0<=n<=0xffffffff for n in v)
           for v in (mode_length,status)):
        return False
    mode,length=mode_length
    return (mode&1!=0 and (mode&8==0 or mode&64!=0) and mode&256==0
            and 0<(length&0xffe0)<=(10<<11) and status[1]==3)


def recovery_interface(connection, unit, port):
    """Selected physical port and original serial; not a diagnostic nonce.

    ADB enumeration is retained as a transport observation, not authenticated
    firmware identity. The operator must still confirm original Recovery and
    no physical reset before the fallback fact may be qualified.
    """
    if (not isinstance(connection,dict) or connection.get('status')!='enumerated' or connection.get('unit_selector_sha256')!=unit
            or connection.get('device_mutations')is not False):
        return False
    matches=connection.get('matches',[])
    return (isinstance(matches,list) and len(matches)==1 and isinstance(matches[0],dict)
            and matches[0].get('physical_usb_port')==port
            and matches[0].get('selected_by')=='unit-serial'
            and matches[0].get('adb_interface_declared')is True
            and matches[0].get('fastboot_interface_declared')is False)


def result(stages, matched, runtime, connection, unit, port, elapsed_ms, *, extended=False):
    complete=(prepared(stages,matched,runtime)
              and type(elapsed_ms)is int and (600_000 if extended else 35_000)<=elapsed_ms<=(750_000 if extended else 180_000)
              and recovery_interface(connection,unit,port))
    return {'schema':1,'kind':'ogen-native-watchdog-recovery-observation',
            'watchdog_handoff_prepared':prepared(stages,matched,runtime),
            'original_serial_adb_return_observed':complete,
            'elapsed_ms':elapsed_ms,'return_connection':connection,
            'host_reset_commands_after_launch':False,'operator_recovery_confirmation_required':True,
            'independent_watchdog_return_verified':False,'installation_admitted':False,
            'hardware_authenticated':False}


def confirmed(observed, observation):
    if observation not in OBSERVATIONS:
        raise ValueError('Explicit original Recovery observation required')
    valid=(isinstance(observed,dict)
           and observed.get('original_serial_adb_return_observed') is True
           and observed.get('host_reset_commands_after_launch') is False
           and observation=='recovery-without-intervention')
    return {'schema':1,'kind':'ogen-native-watchdog-recovery-confirmation',
            'observation':observation,'provenance':'operator-screen-and-no-intervention',
            'independent_watchdog_return_verified':valid,'installation_admitted':False,
            'scope':'exact-diagnostic-image-after-runtime-retirement',
            'early_boot_fault_tested':False,'storage_available':False,
            'hardware_authenticated':False}

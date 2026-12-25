"""Permanent update scope, replayed locally by the board's one evaluator.

This establishes host properties of a BOOT-only update. It does not transfer
measurements from diagnostic binaries to a permanent executable, turn a
watchdog intention into a Recovery observation, or grant a flash permit.
"""


def exact_fields(value, expected, message):
    if any(type(value.get(k)) is not type(v) or value[k] != v for k, v in expected.items()):
        raise ValueError(message)


def validate(plan, meta, returned, bound):
    exact_fields(plan, {'system_volume_owned': True, 'data_reset_allowed': False,
                       'device_mutations': False, 'required_admission': 'permanent',
                       'installation_admitted': False}, 'Update plan expands its scope')
    exact_fields(meta, {'schema': 1, 'device': bound.device,
                       'kind': 'native-core-installation', 'sha256': bound.image_sha256,
                       'installation_mode': 'standalone', 'system_volume_owned': True,
                       'persistent_installation': True, 'uses_shared_kernel': True,
                       'boot_path': 'boot', 'auto_reset_seconds': None,
                       'return_to_fastboot': False, 'normal_boot_probe': False,
                       'input_calibration_unit_sha256': bound.unit_sha256},
                 'Permanent image scope differs from the checked update')
    for name in ('ownership', 'ownership_descriptor_sha256'):
        if not meta.get(name) or meta[name] != returned.get(name):
            raise ValueError('Update would change existing volume ownership')
    if meta['sha256'] == bound.rollback_sha256:
        raise ValueError('Update candidate is already the reserved return')
    if any(v is not False for k, v in meta.items() if k.endswith('_probe')):
        raise ValueError('Diagnostic mode cannot qualify a permanent image')
    if any(meta.get(k, False) is not False for k in ('lab_usb_report', 'native_scene_preview')):
        raise ValueError('Laboratory access cannot enter an installed image')
    native = plan.get('graphics_backend') == 'mali-g71'
    if plan.get('graphics_backend') not in ('cpu', 'mali-g71'):
        raise ValueError('Explicit supported update backend required')
    for name in ('native_graphics_enabled', 'resident_charge_enabled', 'recovery_guard_enabled'):
        if meta.get(name, False) is not native:
            raise ValueError('Update backend, charge service and Recovery guard differ')

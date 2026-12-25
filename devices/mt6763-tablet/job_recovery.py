"""Read-only job closure from the T40 trial owner's verified restoration.

This module neither connects to USB nor admits an installation. A completed
restoration does not imply that the diagnostic succeeded. Journal families with
different return contracts (including permanent installations) are not accepted.
"""
from pathlib import Path

from device_support import lab_repository as repo


RECOVERY_KINDS = frozenset(('recovery-native-diagnostic', 'recovery-original-restore'))
BOOT_KIND = 'normal-boot-native-preview'
MAX_LINEAGE = 16


def inspect(path, unit, root):
    """Return exact journal references after checking the board-owned contract."""
    root = Path(root).resolve()
    profile = repo.object_at(root, root / 'devices/mt6763-tablet/probe.json', 65536)
    if profile.get('schema') != 1 or profile.get('device') != 'mt6763-tablet':
        raise ValueError('Invalid board restoration contract')
    boot = repo.checksum(profile['stock_boot_sha256'])
    recovery = repo.checksum(profile['recovery_trial']['stock_sha256'])
    directory = root / 'state/devices/mt6763-tablet/trials'
    observed = {}

    def journal(source):
        source = repo.local(root, source)
        if source.name != 'session.json' or source.parent.parent != directory:
            raise ValueError('Recovery owner must be a board-local trial journal')
        if source in observed:
            return observed[source][1]
        if len(observed) >= MAX_LINEAGE:
            raise ValueError('Restoration lineage exceeds its bound')
        reference = repo.reference(root, source, 512 * 1024)
        value = repo.object_at(root, source, 512 * 1024)
        repo.verify_reference(root, reference, 512 * 1024)
        if (value.get('schema') != 1 or value.get('device') != 'mt6763-tablet'
                or value.get('unit_selector_sha256') != unit
                or value.get('kind') not in RECOVERY_KINDS | {BOOT_KIND}):
            raise ValueError('Restoration owner identity differs from the job')
        original = boot if value['kind'] == BOOT_KIND else recovery
        if value.get('original_sha256') != original:
            raise ValueError('Restoration owner uses a different original')
        observed[source] = (reference, value)
        return value

    def anchor(source):
        seen = set()
        while True:
            source = repo.local(root, source)
            if source in seen:
                raise ValueError('Cyclic restoration lineage')
            seen.add(source)
            value = journal(source)
            if value['kind'] not in RECOVERY_KINDS:
                raise ValueError('Recovery lineage cannot consume a boot preview')
            if value['kind'] != 'recovery-original-restore' or 'resumes' not in value:
                return source
            source = value['resumes']

    owner = journal(path)
    if owner.get('restore_pending') is not False:
        raise ValueError('Existing BSP owner must first verify restoration')
    if owner.get('phase') == 'restored_after_resume':
        if owner['kind'] not in RECOVERY_KINDS:
            raise ValueError('Boot previews do not use Recovery resume lineage')
        verified = journal(owner['resolved_by'])
        if anchor(path) != anchor(owner['resolved_by']):
            raise ValueError('Verified restoration belongs to another trial')
    else:
        verified = owner
    if (verified.get('phase') != 'restored_and_verified'
            or verified.get('restore_pending') is not False
            or verified.get('boot_sha256') != boot
            or verified.get('recovery_sha256') != recovery):
        raise ValueError('Exact boot and recovery readback is required')
    if owner['kind'] == BOOT_KIND and (owner.get('boot_path') != 'boot'
                                      or owner.get('artifact_kind') != 'native-core-preview'):
        raise ValueError('Invalid normal-boot preview owner')
    return [reference for reference, _ in observed.values()]

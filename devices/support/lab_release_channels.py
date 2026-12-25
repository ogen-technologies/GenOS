"""Rebuildable channel heads from immutable library publication receipts.

The caller holds the library publication lock. There is one commit file per
promotion, so interruption cannot leave an authoritative head ahead of its
receipt. No image payload or unit evidence is read to rebuild these projections.
"""
from pathlib import Path

from . import lab_repository as repo
from .catalog import identifier


MAX_RELEASES = 256
MAX_PROMOTIONS = 64
CHANNELS = ('experimental', 'candidate', 'stable')
VERSIONS = ('root', 'timestamp', 'snapshot', 'targets')
HASHES = ('timestamp_hash', 'snapshot_hash', 'targets_hash')
EMPTY_CHECKPOINT = {**dict.fromkeys(VERSIONS, 0), 'observed_time': 0,
                    **dict.fromkeys(HASHES, '')}
MAX_INTEGER = 9_007_199_254_740_991


def record(root, path):
    path = repo.local(root, path)
    value = repo.object_at(root, path, 32768)
    if (value.get('schema') != 1 or value.get('kind') != 'ogen-system-release'
            or value.get('deployment_authorized') is not False
            or repo.identity(value['descriptor']) != value.get('id')
            or path != Path(root).resolve() / 'state/releases' / value['id'] / 'release.json'):
        raise ValueError('Invalid immutable library release')
    release = value['descriptor']['release']
    identifier(release['device']); identifier(release['variant'])
    if type(release['sequence']) is not int or not 1 <= release['sequence'] <= MAX_INTEGER:
        raise ValueError('Invalid release sequence')
    return value


def checkpoint(value):
    if not isinstance(value, dict) or set(value) != set(EMPTY_CHECKPOINT):
        raise ValueError('Invalid publication checkpoint')
    for key in (*VERSIONS, 'observed_time'):
        if type(value[key]) is not int or not 1 <= value[key] <= MAX_INTEGER:
            raise ValueError('Invalid publication version or clock')
    for key in HASHES:
        repo.checksum(value[key])
    return value


def follows(previous, current):
    """Historical metadata and release order are checked independently."""
    checkpoint(current)
    for key in (*VERSIONS, 'observed_time'):
        if current[key] < previous[key]:
            raise ValueError('Publication checkpoint would roll back')
    for role in ('timestamp', 'snapshot', 'targets'):
        if previous[role] and current[role] == previous[role] and current[role+'_hash'] != previous[role+'_hash']:
            raise ValueError('Publication metadata changed under the same version')


def release_follows(previous, current):
    before = previous['descriptor']['release']['sequence']
    after = current['descriptor']['release']['sequence']
    if after < before or (after == before and current['id'] != previous['id']):
        raise ValueError('Channel cannot replace its release with an older or conflicting sequence')


def history(root, device, variant):
    """Read bounded receipt headers, verifying evidence only for this target."""
    identifier(device); identifier(variant)
    entries = []
    base = Path(root).resolve() / 'state/releases'
    for path in repo.bounded_entries(root, base, '*/release.json', MAX_RELEASES):
        release_record = record(root, path)
        release = release_record['descriptor']['release']
        if (release['device'], release['variant']) != (device, variant):
            continue
        for event_path in repo.bounded_entries(root, path.parent/'promotions', '*.json', MAX_PROMOTIONS):
            event = repo.object_at(root, event_path, 16384)
            if (event.get('schema') != 1 or event.get('channel') not in CHANNELS
                    or event.get('release') != release_record['id']
                    or event.get('deployment_authorized') is not False
                    or event.get('hardware_qualified') is not False):
                raise ValueError('Invalid publication receipt')
            checkpoint(event['checkpoint'])
            versions = {key: value for key, value in event['checkpoint'].items() if key != 'observed_time'}
            expected_id = repo.identity({'channel': event['channel'], 'release': release_record['id'],
                                         'checkpoint': versions})
            if event_path.name != expected_id + '.json':
                raise ValueError('Publication receipt identity differs from its contents')
            repo.verify_reference(root, event['metadata'], 512*1024)
            repo.verify_reference(root, event['root'], 128*1024)
            if event['root']['sha256'] != repo.checksum(event['pinned_root_sha256']):
                raise ValueError('Publication root pin differs from its archived bytes')
            entries.append({'path': event_path, 'record': release_record, 'event': event})
    # A new channel cannot silently introduce another trust root for this BSP.
    if len({item['event']['pinned_root_sha256'] for item in entries}) > 1:
        raise ValueError('Conflicting trust roots in target publication history')
    for channel in CHANNELS:
        head(entries, channel)
    return entries


def head(entries, channel):
    ordered = sorted((item for item in entries if item['event']['channel'] == channel),
                     key=lambda item: tuple(item['event']['checkpoint'][key] for key in
                                            ('timestamp', 'snapshot', 'targets', 'root', 'observed_time')))
    previous = None
    for current in ordered:
        if previous is not None:
            follows(previous['event']['checkpoint'], current['event']['checkpoint'])
            release_follows(previous['record'], current['record'])
        previous = current
    return previous


def projection(root, device, variant):
    with repo.locked(root, Path(root)/'state/releases/.publish.lock'):
        entries = history(root, device, variant)
        result = {'schema': 1, 'device': device, 'variant': variant, 'channels': {}}
        for channel in CHANNELS:
            latest = head(entries, channel)
            if latest is not None:
                result['channels'][channel] = {
                    'descriptor': latest['record']['descriptor'],
                    'receipt': repo.reference(root, latest['path'], 16384),
                    'checkpoint': latest['event']['checkpoint'],
                }
        return result

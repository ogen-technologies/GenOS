"""Normalize a captured session offline; no USB or deployment entry point."""
import argparse
import json
from pathlib import Path
import re

import core_preview
from device_support.recovery_trial import Journal, recovery_anchor


def analyze(journal):
    from device_support.discovery.bundle import read
    # Boot journals deliberately do not expand the recovery restorer's kinds.
    envelope=json.loads(read(journal,512*1024))
    if envelope.get('kind')=='normal-boot-native-preview':
        from normal_boot_trial import analyze as analyze_boot
        return analyze_boot(journal)
    requested=Journal.open(journal,'mt6763-tablet','')
    anchor,original_digest=recovery_anchor(requested)
    original=Journal.open(anchor,'mt6763-tablet','')
    session=original.data
    if (session.get('device')!='mt6763-tablet' or session.get('artifact_kind')!='native-core-preview'
            or not re.fullmatch('[a-f0-9]{64}',session.get('image_sha256',''))):
        raise ValueError('A device-bound native core trial journal is required')
    profile=core_preview.contract()
    if original_digest!=profile.stock_recovery_sha256:
        raise ValueError('Recovery lineage uses another original image')
    restored_journal=requested
    if requested.path==original.path and session.get('resolved_by'):
        restored_journal=Journal.open(session['resolved_by'],'mt6763-tablet','')
    if recovery_anchor(restored_journal)!=(original.path,original_digest):
        raise ValueError('Recovery results belong to another diagnostic lineage')
    after=session.get('trace_records_after',[])
    source='native-observation'
    if not after and restored_journal.path!=original.path:
        after=restored_journal.data.get('trace_records',[])
        source='captured-during-original-restoration'
    observation=core_preview.summarize(session.get('trace_records_before',[]),
                                       after,session['diagnostic_session'])
    if observation.get('storage_layout') is not None:
        from storage_reference import matches
        layout=observation['storage_layout']
        layout['reference_verified']=matches(observation,session.get('storage_reference'),session.get('unit_selector_sha256'))
        if layout['complete'] and not layout['reference_verified']:
            observation['device_lab_findings'].append({'code':'storage-reference-mismatch','peripheral':'emmc',
                'next':'Compare the saved native checksums with the selected-unit read-only reference','automatic_action':False})
    if observation.get('storage_write') is not None:
        import storage_fixture
        from device_support import lab_fixture
        import zlib
        write=observation['storage_write'];fixture=session.get('storage_write_fixture')
        bound=False
        try:
            storage_fixture.validate_unit(fixture,session.get('unit_selector_sha256'))
            data=lab_fixture.initial(fixture['token']);first=lab_fixture.OFFSET
            bound=(write['first_lba']==fixture['write_lba'] and write['second_lba']==fixture['write_lba']+1
                and write['initial_crc32']==[zlib.crc32(data[first:first+512]),zlib.crc32(data[first+512:first+1024])]
                and write['pattern_crc32']==[zlib.crc32(bytes(b^0xa5 for b in data[first:first+512])),
                                               zlib.crc32(bytes(b^0x3c for b in data[first+512:first+1024]))])
        except (ValueError,TypeError,KeyError):pass
        post=session.get('storage_write_postflight') or {}
        write['scope_matches_fixture']=bound
        write['post_reset_verified']=bound and all(post.get(key) is True for key in
            ('extent_unchanged','file_matches_expected','raw_matches_expected','file_matches_raw','guard_bytes_verified'))
        write['fixture_removed']=session.get('storage_write_fixture_removed') is True
        if not (bound and write['post_reset_verified'] and write['fixture_removed']):
            observation['device_lab_findings'].append({'code':'storage-write-postflight-required','peripheral':'emmc',
                'next':'Verify the reset marker and guard bytes, then remove the journal-bound disposable file after restoring originals','automatic_action':False})
    if observation.get('storage_volume') is not None:
        import storage_volume_fixture
        from device_support import lab_volume
        volume=observation['storage_volume'];fixture=session.get('storage_volume_fixture');bound=False
        try:
            storage_volume_fixture.validate_unit(fixture,session.get('unit_selector_sha256'))
            scope=lab_volume.decode_plan(lab_volume.encode(fixture))
            bound=(volume['first_lba']==scope['first'] and volume['sectors']==scope['sectors'])
        except (ValueError,TypeError,KeyError):pass
        post=session.get('storage_volume_postflight') or {}
        volume['scope_matches_fixture']=bound
        volume['post_reset_verified']=bound and all(post.get(key) is True for key in
            ('encrypted_store_verified','aad_binding_verified','guard_bytes_verified','extent_unchanged','file_matches_raw'))
        volume['fixture_removed']=session.get('storage_volume_fixture_removed') is True
        if not (bound and volume['post_reset_verified'] and volume['fixture_removed']):
            observation['device_lab_findings'].append({'code':'storage-volume-postflight-required','peripheral':'emmc',
                'next':'Verify the v7 encrypted store after reset and remove the journal-bound factory inode after restoring originals','automatic_action':False})
    final=restored_journal.data
    observation['fastboot_return_observed']=session.get('native_fastboot_return_observed') is True
    restored=(final.get('phase')=='restored_and_verified' and final.get('restore_pending') is False
              and final.get('boot_sha256')==profile.stock_boot_sha256
              and final.get('recovery_sha256')==profile.stock_recovery_sha256)
    findings=list(observation['device_lab_findings'])
    if not restored:
        findings.insert(0,{'code':'original-restoration-pending','peripheral':'boot',
                          'next':'Restore and verify the exact originals before any new trial','automatic_action':False})
    return {'schema':1,'kind':'ogen-native-session-results','device':'mt6763-tablet',
            'device_mutations':False,'hardware_authenticated':False,'installation_ready':False,
            'diagnostic_sha256':session['image_sha256'],
            'unit_selector_sha256':session.get('unit_selector_sha256'),
            'diagnostic_image_readback_verified':session.get('diagnostic_readback_sha256')==session['image_sha256'],
            'trace_capture_source':source,
            'fresh_native_session':observation['diagnostic_session_matched'] is True,
            'restoration_verified':restored,'observation':observation,
            'peripherals':observation['peripheral_observations'],
            'findings':findings}


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--journal',type=Path,required=True)
    args=parser.parse_args()
    try:print(json.dumps(analyze(args.journal),indent=2))
    except (ValueError,OSError,KeyError) as error:parser.exit(2,str(error)+'\n')

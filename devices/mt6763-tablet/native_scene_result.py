"""Session-bound evidence for real OGEN UI scenes on the native compositor.

Submission counts cannot qualify display acceptance, cleanup or installation.
All lifecycle evidence must be present in the same, matched report envelope.
"""
import math
import struct


def public_mesh(stages):
    """All fixture vertices, bounded workspace and independent RGB success map."""
    def pair(tag):
        p=stages.get(tag)
        return p if isinstance(p,(tuple,list)) and len(p)==2 and all(
            type(n)is int and 0<=n<1<<64 for n in p) else None
    def split(words):
        return [part for word in words for part in (word&0xffffffff,word>>32)]
    header,finished=pair(0x5c0),pair(0x5c1)
    valid=bool(header and tuple(header)==(1,2) and finished and tuple(finished)==(2,0))
    records=[]
    for case,batches,base,workspace_base in ((34,2,0x5c8,0x5f0),(35,256,0x5d8,0x600)):
        fields=[pair(base+i) for i in range(6)]
        workspace=[pair(workspace_base+i) for i in range(14)]
        if any(p is None for p in fields+workspace):
            valid=False
            continue
        n,identity,vertices,bad_jobs=split(fields[0])
        bad,first=split([fields[1][0]])
        maximum=fields[5][0]
        maximum_float=struct.unpack('<f',struct.pack('<I',maximum))[0] if maximum<1<<32 else math.nan
        finite_count=fields[5][1]
        consistent=bool((identity,n,vertices)==(case,batches,1536) and bad_jobs<=2*batches
            and bad<=vertices and finite_count<=bad and fields[1][1]==0
            and math.isfinite(maximum_float) and maximum_float>=0
            and ((bad==0 and first==0xffffffff and maximum_float<=1/256
                  and all(p==(0,0) or p==[0,0] for p in fields[2:5]))
                 or (bad>0 and first<vertices)))
        valid &= consistent
        records.append({'case':identity,'batches':n,'vertices':vertices,'bad_jobs':bad_jobs,
                        'bad_positions':bad,'first_bad_vertex':None if first==0xffffffff else first,
                        'actual_bits':split(fields[2]),'expected_bits':split(fields[3]),
                        'input_bounds_bits':split(fields[4]),'maximum_error_bits':maximum,
                        'maximum_error':maximum_float if math.isfinite(maximum_float) else None,
                        'nonfinite_vertices':finite_count,'consistent':consistent,
                        'workspace_u64':[word for p in workspace for word in p]})
    masks=[pair(0x5e0+i) for i in range(4)]
    bitmap=[word for p in masks if p is not None for word in p]
    matches=sum(word.bit_count() for word in bitmap)
    first_missing=next((i for i in range(len(bitmap)*64) if not (bitmap[i//64]>>(i%64))&1),0xffff)
    comparison=pair(0x523)
    mask_valid=bool(len(bitmap)==8 and comparison and comparison[0]&0xffffffff==512
                    and comparison[0]>>32==512-matches and (comparison[1]>>32)&0xffff==first_missing)
    valid &= mask_valid
    return {'schema':1,'present':0x5c0 in stages,'complete_consistent':bool(valid),
            'all_positions_match':bool(valid and all(r['bad_positions']==r['bad_jobs']==0 for r in records)),
            'records':records,'flat_interleaved_success_mask':bitmap,'matching_samples':matches,
            'sample_order':'128 cells row-major, 4 samples per cell; low bit first',
            'production_memory_available':False}


def public_varyings(stages):
    """Fixed public first-vertex payloads; preserve bits, including invalid floats."""
    def pair(tag):
        p=stages.get(tag)
        return p if isinstance(p,(tuple,list)) and len(p)==2 and all(
            type(n)is int and 0<=n<1<<64 for n in p) else None
    header,finished=pair(0x578),pair(0x579)
    valid=bool(header and tuple(header)==(1,4) and finished and tuple(finished)==(4,0))
    records=[]
    for n,identity in enumerate(((18,0),(18,1),(19,1),(19,2))):
        fields=[pair(0x580+n*9+i) for i in range(9)]
        if any(p is None for p in fields):
            valid=False
            continue
        case,batch=fields[0][0]>>32,fields[0][0]&0xffffffff
        consistent=(case,batch)==identity and fields[0][1]==32
        valid &= consistent
        raw=[part for p in fields[1:] for word in p for part in (word&0xffffffff,word>>32)]
        floats=[struct.unpack('<f',struct.pack('<I',word))[0] for word in raw]
        records.append({'case':case,'batch':batch,'consistent':consistent,'bits':raw,
                        'float4':[[f if math.isfinite(f) else None for f in floats[i:i+4]]
                                  for i in range(0,32,4)],
                        'all_finite':all(math.isfinite(f) for f in floats)})
    return {'schema':1,'present':0x578 in stages,'complete_consistent':bool(valid),
            'records':records,'production_memory_available':False}


def public_geometry(stages):
    """Optional fixed public-fixture trace; never qualifies pixel correctness."""
    expected=[(18,0),(18,1),(19,0),(19,1),(19,2),(19,3),(19,254),(19,255)]
    def pair(tag):
        p=stages.get(tag)
        return p if isinstance(p,(tuple,list)) and len(p)==2 and all(
            type(n)is int and 0<=n<1<<64 for n in p) else None
    header,finished=pair(0x538),pair(0x539)
    valid=bool(header and tuple(header)==(1,8) and finished and tuple(finished)==(8,0))
    records=[]
    for n,identity in enumerate(expected):
        fields=[pair(0x540+n*5+i) for i in range(5)]
        if any(p is None for p in fields):
            valid=False
            continue
        case,batch=fields[0][0]>>32,fields[0][0]&0xffffffff
        consistent=(case,batch)==identity and fields[4][1]==0
        valid &= consistent
        packed=[fields[0][1]]+[word for p in fields[1:4] for word in p]+[fields[4][0]]
        raw=[part for word in packed for part in (word&0xffffffff,word>>32)]
        floats=[struct.unpack('<f',struct.pack('<I',word))[0] for word in raw[2:14]]
        records.append({'case':case,'batch':batch,'consistent':consistent,
                        'vertex_status':raw[0],'tiler_status':raw[1],
                        'first_position_bits':raw[2:6],'last_position_bits':raw[6:10],
                        'first_local_varying_bits':raw[10:14],
                        'position_and_local_floats':[f if math.isfinite(f) else None for f in floats],
                        'first_input_xy':[x if x<1<<31 else x-(1<<32) for x in raw[14:]]})
    return {'schema':1,'present':0x538 in stages,'complete_consistent':bool(valid),
            'all_jobs_completed':bool(valid and all(r['vertex_status']==r['tiler_status']==1 for r in records)),
            'records':records,'production_memory_available':False}


def pixel_comparison(stages):
    """Numeric evidence from public synthetic samples; never a panel/FPS claim."""
    def pair(tag):
        value=stages.get(tag)
        return value if isinstance(value,(tuple,list)) and len(value)==2 and all(
            type(n)is int and 0<=n<1<<64 for n in value) else None
    header,finished,reference=pair(0x530),pair(0x531),pair(0x532)
    cases=[]
    version=header[0] if header else None
    count={1:16,2:34,3:36,4:42,5:36,6:48}.get(version,0)
    valid=bool(header and count and tuple(header)==(version,count))
    for index in range(count):
        value=pair(0x500+index)
        if value is None:
            valid=False
            continue
        samples=value[0]&0xffffffff
        mismatches=value[0]>>32
        maximum=value[1]>>56
        first=(value[1]>>32)&0xffff
        consistent=bool(samples==(256 if index<12 else 512) and mismatches<=samples
            and value[1]&(0xff<<48)==0 and value[1]&0xff000000==0
            and ((mismatches==0 and first==0xffff and maximum<=1)
                 or (mismatches>0 and first<samples and maximum>1)))
        valid &= consistent
        cases.append({'index':index,'samples':samples,'mismatches':mismatches,
                      'maximum_channel_error':maximum,
                      'first_mismatch':None if first==0xffff else first,
                      'actual_rgb_at_first_mismatch':value[1]&0xffffff,
                      'consistent':consistent})
    valid &= bool(finished and tuple(finished)==(count,0) and reference
                  and reference[1]==512 and 32<=reference[0]<=512)
    if version in (2,3,4,5,6):
        for tag in (0x533,0x534):
            mixed=pair(tag)
            valid &= bool(mixed and mixed[1]==384 and 32<=mixed[0]<=384)
    flat_header,flat_end=pair(0x5b0),pair(0x5b1)
    flat_complete=bool(flat_header and flat_end and tuple(flat_header)==(1,2) and tuple(flat_end)==(2,0))
    if version in (3,4,5,6):
        valid &= flat_complete
    chain_contract={0x5b2:(1,3),0x5b3:(3,0),0x5b4:(1,36),0x5b5:(2,38),0x5b6:(3,40)}
    chain_complete=all(pair(tag) is not None and tuple(pair(tag))==value
                       for tag,value in chain_contract.items())
    if version==4:
        valid &= chain_complete
    raster_contract={0x620:(1,3),0x621:(3,0),0x622:(1,36),0x623:(2,40),0x624:(3,44)}
    raster_complete=all(pair(tag) is not None and tuple(pair(tag))==value
                        for tag,value in raster_contract.items())
    for tag in (0x625,0x626,0x627):
        reference=pair(tag)
        raster_complete &= bool(reference and reference[1]==384 and 32<=reference[0]<=384)
    if version==6:
        valid &= raster_complete
    mesh=public_mesh(stages)
    if version==5:
        valid &= mesh['complete_consistent']
    return {'schema':1,'present':0x530 in stages,'complete_consistent':bool(valid),
            'campaign_version':version,'expected_frames':count,
            'verified':bool(valid and all(c['mismatches']==0 for c in cases)
                            and (version!=5 or mesh['all_positions_match'])),
            'cases':cases,'rgb_tolerance':1,'compares_all_pixels':False,
            'panel_stability_proven':False,'private_pixels_available':False,
            'public_geometry':public_geometry(stages),'public_varyings':public_varyings(stages),
            'public_mesh':mesh,
            'public_raster':{'present':version==6,'complete_consistent':bool(version==6 and raster_complete),
                             'pairs':{'invalidate_tiler':[36,37,38,39],'late_fragments':[40,41,42,43],
                                      'invalidate_late_fragments':[44,45,46,47]} if version==6 else {},
                             'case_order':'flat grouped/interleaved, normal grouped/interleaved',
                             'production_configuration_changed':False},
            'flat_fragment':{'present':version in (3,4,5,6),'complete_consistent':bool(version in (3,4,5,6) and flat_complete),
                             'case_indices':[34,35] if version in (3,4,5,6) else [],
                             'interior_samples_per_case':384,'background_samples_per_case':128},
            'public_chain':{'present':version==4,'complete_consistent':bool(version==4 and chain_complete),
                            'pairs':{'serial':[36,37],'prefetch':[38,39],'serial_prefetch':[40,41]}
                                    if version==4 else {},
                            'production_configuration_changed':False}}


def summarize(stages, matched):
    if not matched or 0x380 not in stages:
        return None
    def pair(tag):
        value = stages.get(tag)
        return (value if isinstance(value, (tuple, list)) and len(value) == 2
                and all(type(n) is int and 0 <= n < 1 << 64 for n in value) else None)
    pairs = {tag: pair(tag) for tag in range(0x380, 0x388)}
    pixels=pixel_comparison(stages)
    extra=pixels['expected_frames'] if pixels['present'] else 0
    complete = all(v is not None for tag,v in pairs.items() if tag != 0x381)
    valid = bool(complete and tuple(pairs[0x380]) == (1, 72)
                 and pairs[0x382][0] <= 72 and pairs[0x382][1] <= 7
                 and pairs[0x383][0] <= 3 and pairs[0x383][1] <= 75+extra
                 and pairs[0x384][0] <= 1 and pairs[0x384][1] <= pairs[0x384][0]
                 and pairs[0x385][0] < 72 and pairs[0x385][1] <= 6
                 and pairs[0x387][1] == 0)
    passed = bool(valid and pairs[0x381] is not None and tuple(pairs[0x381]) == (2, 72)
                  and tuple(pairs[0x382]) == (72, 7)
                  and tuple(pairs[0x383]) == (3, 72+extra)
                  and tuple(pairs[0x384]) == (1, 1)
                  and tuple(pairs[0x385]) == (71, 0)
                  and 0 < pairs[0x386][0] <= pairs[0x386][1] < 32_000_000
                  and 0 < pairs[0x387][0] <= pairs[0x386][1])
    initialization,driver,register=pair(0x388),pair(0x389),pair(0x38a)
    return {'schema': 1, 'kind': 'native-public-ogen-scene-campaign',
            'status_consistent': valid, 'scene_campaign_verified': passed,
            'presented_frames': pairs[0x382][0] if valid else None,
            'profile_mask': pairs[0x382][1] if valid else None,
            'inflight_revocations': pairs[0x383][0] if valid else None,
            'display_accepted_frames': pairs[0x383][1] if valid else None,
            'recovery_verified': bool(valid and pairs[0x384][0]),
            'power_and_rail_restored': bool(valid and pairs[0x384][1]),
            'last_case': pairs[0x385][0] if valid else None,
            'error': pairs[0x385][1] if valid else None,
            'maximum_case_us': pairs[0x386][0] if valid else None,
            'total_case_us': pairs[0x386][1] if valid else None,
            'total_encode_us': pairs[0x387][0] if valid else None,
            'pixel_comparison':pixels,
            'pixel_conformance_verified':bool(passed and pixels['verified']),
            'initialization_phase': initialization[0] if initialization else None,
            'initialization_elapsed_us': initialization[1] if initialization else None,
            'driver_phase': driver[0] if driver else None,
            'driver_pass': driver[1] >> 32 if driver else None,
            'driver_pass_count': driver[1] & 0xffffffff if driver else None,
            'driver_register': register[0] if register else None,
            'driver_value': register[1] if register else None,
            'physical_fps': None, 'hardware_authenticated': False,
            'user_volume_available': False, 'accelerated_ready': False}

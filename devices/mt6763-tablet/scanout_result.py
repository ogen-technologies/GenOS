"""Decode a session-bound read-only OVL0 sample, never a display qualification."""


def _wide(value):
    return type(value) is int and 0 <= value < 1 << 64


def update_trial(stages, identity):
    if 0x340 not in stages:
        return None
    if stages[0x340][0] == 3:
        return _shadow_update(stages, identity)
    if stages[0x340][0] == 4:
        return _quiescent_update(stages, identity)
    pairs = [stages.get(t, (None, None)) for t in range(0x340, 0x348)]
    valid = all(_wide(a) and _wide(b) for a, b in pairs)
    (version, code), (flow0, flow1), (delay0, delay1), (addresses, request), (frames0, frames1), (tick0, tick1), (flags, hz), (reg, value) = pairs
    initial_clock = final_clock = None
    if valid and version == 2:
        initial_clock, flags = flags >> 32, flags & 0xffffffff
        final_clock, request = request >> 32, request & 0xffffffff
    valid = bool(valid and version in (1, 2) and code < 1 << 32 and (code & 0xffff) in (0, 3)
                 and flow0 < 1 << 32 and flow1 < 1 << 32 and request < 1 << 32
                 and frames0 <= 2 and frames1 <= 2 and flags <= 1023 and hz == 13000000
                 and reg < 1 << 32 and value < 1 << 32)
    restored = bool(valid and flags & 512 and addresses == (0x7f140000 | (0x7f528000 << 32)) and request == 0)
    clock_restored = bool(valid and version == 2 and flags & 512
                          and final_clock == initial_clock and initial_clock in (0, 1))
    irq = identity.get('display_interrupts') or {}
    path = identity.get('display_path') or {}
    passed = bool(valid and restored and code == 3 and flags == 1023
                  and (version == 1 or clock_restored)
                  and flow0 & 0x3ff in (1, 2) and flow1 & 0x3ff in (1, 2)
                  and delay0 < hz // 20 and delay1 < hz // 20
                  and frames0 == frames1 == 2 and 0 < tick0 < tick1
                  and irq.get('observed_frame_end_irqs_verified') is True
                  and path.get('complete') is True and path.get('changed_words') == 0)
    return {'kind':'native-display-update-trial','result_version':version,'status_consistent':valid,
            'code':code,'flags':flags,'buffer_switch_verified':passed,'addresses_restored':restored,
            'flow_at_acquisition':[flow0,flow1],'acquisition_ticks':[delay0,delay1],
            'post_switch_frame_irqs':[frames0,frames1],'last_frame_ticks':[tick0,tick1],
            'final_addresses':[addresses & 0xffffffff, addresses >> 32] if _wide(addresses) else None,
            'final_request':request,'last_register':reg,'last_value':value,'counter_hz':hz,
            'initial_clock_configuration':initial_clock,'final_clock_configuration':final_clock,
            'clock_configuration_restored':clock_restored,
            'reader_retirement_verified':False,'gpu_to_display_mapping_verified':False,
            'vblank_verified':False,'presentation_authorized':False,'accelerated_ready':False}


def _shadow_update(stages, identity):
    """Working-bank confirmation, distinct from historical mutex experiments."""
    pairs = [stages.get(t, (None, None)) for t in range(0x340, 0x348)]
    (version, code), active, delays, (addresses, enable), frames, ticks, (flags, hz), (reg, value) = pairs
    valid = bool(all(_wide(a) and _wide(b) for a, b in pairs)
                 and type(version) is int and version == 3 and code < 1 << 32
                 and (code & 0xffff) in (0, 3) and all(a < 1 << 32 for a in active)
                 and enable < 1 << 32 and all(f <= 2 for f in frames)
                 and flags <= 1023 and hz == 13000000 and reg < 1 << 32 and value < 1 << 32)
    restored = bool(valid and flags & 512 and enable == 1
                    and addresses == (0x7f140000 | (0x7f528000 << 32)))
    irq = identity.get('display_interrupts') or {}
    path = identity.get('display_path') or {}
    passed = bool(valid and restored and code == 3 and flags == 1023
                  and active == (0x7f910000, 0x7f910000)
                  and all(0 < d < hz // 10 for d in delays) and frames == (2, 2)
                  and 0 < ticks[0] < ticks[1] and ticks[1]-ticks[0] >= delays[1]
                  and irq.get('observed_frame_end_irqs_verified') is True
                  and path.get('complete') is True and path.get('changed_words') == 0)
    return {'kind':'native-display-update-trial','result_version':version,'status_consistent':valid,
            'code':code,'flags':flags,'buffer_switch_verified':passed,'addresses_restored':restored,
            'working_bank_verified':passed,'working_addresses':list(active),
            'latch_observation_ticks':list(delays),'post_switch_frame_irqs':list(frames),
            'last_frame_ticks':list(ticks),'final_display_enable':enable,
            'final_addresses':[addresses & 0xffffffff, addresses >> 32] if _wide(addresses) else None,
            'last_register':reg,'last_value':value,'counter_hz':hz,
            'reader_retirement_verified':False,'gpu_to_display_mapping_verified':False,
            'vblank_verified':False,'presentation_authorized':False,'accelerated_ready':False}


def _quiescent_update(stages, identity):
    """Disabled/idle programming and resumed frames, never a private reuse grant."""
    pairs = [stages.get(t, (None, None)) for t in range(0x340, 0x348)]
    (version, code), idle, delays, (addresses, enable), frames, ticks, (flags, hz), (reg, value) = pairs
    valid = bool(all(_wide(a) and _wide(b) for a, b in pairs)
                 and type(version) is int and version == 4 and code < 1 << 32
                 and (code & 0xffff) in (0, 3) and all(a >> 32 <= 2 for a in idle)
                 and enable < 1 << 32 and all(f <= 2 for f in frames)
                 and flags <= 1023 and hz == 13000000 and reg < 1 << 32 and value < 1 << 32)
    restored = bool(valid and flags & 512 and enable == 1
                    and addresses == (0x7f140000 | (0x7f528000 << 32)))
    flows = [v & 0xffffffff if _wide(v) else None for v in idle]
    samples = [v >> 32 if _wide(v) else None for v in idle]
    stopped = [v & 0xffffffff if _wide(v) else None for v in delays]
    total = [v >> 32 if _wide(v) else None for v in delays]
    irq = identity.get('display_interrupts') or {}
    path = identity.get('display_path') or {}
    passed = bool(valid and restored and code == 3 and flags == 1023
                  and samples == [2, 2] and frames == (2, 2)
                  and all(f & 0x3ff in (1, 2) and f & 0xf0000 == 0xf0000 for f in flows)
                  and all(0 < s < t < hz // 10 for s, t in zip(stopped, total))
                  and 0 < ticks[0] < ticks[1] and ticks[1] - ticks[0] >= total[1]
                  and irq.get('observed_frame_end_irqs_verified') is True
                  and path.get('complete') is True and path.get('changed_words') == 0)
    return {'kind':'native-display-update-trial','result_version':version,'status_consistent':valid,
            'code':code,'flags':flags,'buffer_switch_verified':passed,'addresses_restored':restored,
            'quiescent_update_verified':passed,'flow_at_stop':flows,'idle_samples':samples,
            'stop_ticks':stopped,'transaction_ticks':total,'post_switch_frame_irqs':list(frames),
            'last_frame_ticks':list(ticks),'final_display_enable':enable,
            'final_addresses':[addresses & 0xffffffff, addresses >> 32] if _wide(addresses) else None,
            'last_register':reg,'last_value':value,'counter_hz':hz,
            'reader_retirement_verified':False,'gpu_to_display_mapping_verified':False,
            'vblank_verified':False,'presentation_authorized':False,'accelerated_ready':False}


def path_observation(stages):
    """A complete read survey is not a mapping, DMA or presentation grant."""
    if 0x330 not in stages:
        return None
    version, changed = stages[0x330]
    start, end = stages.get(0x33b, (None, None))
    valid = (type(version) is int and version == 1 and _wide(changed)
             and (changed < 1 << 38 or changed == 1 << 63)
             and _wide(start) and _wide(end) and end >= start)
    words = []
    for tag in range(0x331, 0x33b):
        a, b = stages.get(tag, (None, None))
        if not _wide(a) or not _wide(b):
            break
        words.extend((a & 0xffffffff, a >> 32, b & 0xffffffff, b >> 32))
    complete = bool(valid and changed != 1 << 63 and len(words) == 40 and words[38:] == [0, 0])
    valid = bool(valid and (complete or changed == 1 << 63 and not any(t in stages for t in range(0x331, 0x33b))))
    result = {'kind':'native-inherited-display-path', 'result_version':version,
              'status_consistent':valid, 'complete':complete,
              'changed_words':changed if complete else None,
              'read_error':bool(valid and changed == 1 << 63),
              'sample_duration_ticks':end-start if valid else None,
              'register_reads':76 if complete else None, 'register_writes':0,
              'gpu_to_display_mapping_verified':False, 'reader_retirement_verified':False,
              'vblank_verified':False, 'presentation_authorized':False, 'accelerated_ready':False}
    if not complete:
        return result
    result['raw_words'] = words
    result['larb0'] = {'ovl0_port':words[0], 'rdma0_port':words[1],
                       'ovl0_translation_enabled':bool(words[0]&1),
                       'rdma0_translation_enabled':bool(words[1]&1),
                       'repeat_equal':not bool(changed&3)}
    result['rdma0'] = dict(zip(('interrupt_enable','interrupt_status','global_control',
        'size0','size1','memory_control','memory_pitch','memory_bus_address'),words[2:10]))
    result['rdma0']['memory_mode'] = bool(words[4]&2)
    result['dsi0'] = dict(zip(('start','interrupt_enable','interrupt_status','common_control','mode_control'), words[10:15]))
    result['mutex_global'] = dict(zip(('interrupt_enable','interrupt_status','configuration'),words[15:18]))
    result['mutexes'] = [dict(index=i,**dict(zip(('enable','request','reset','sof','modules'),words[18+i*5:23+i*5]))) for i in range(4)]
    return result


def summarize(stages):
    if 0x310 not in stages:
        return None
    version, code = stages[0x310]
    start, end = stages.get(0x318, (None, None))
    valid = (type(version) is int and version == 1 and _wide(code)
             and code in (0, 1 << 32, 1) and _wide(start) and _wide(end) and end >= start)
    words = []
    for tag in range(0x311, 0x318):
        a, b = stages.get(tag, (None, None))
        if not _wide(a) or not _wide(b):
            break
        words.extend((a & 0xffffffff, a >> 32, b & 0xffffffff, b >> 32))
    complete = bool(valid and code != 1 and len(words) == 28 and words[-1] == 0)
    valid = bool(valid and (complete or code == 1 and not any(t in stages for t in range(0x311, 0x318))))
    result = {'kind': 'native-inherited-display-observation', 'result_version': version,
              'status_consistent': valid, 'complete': complete,
              'repeat_equal': bool(complete and code == 1 << 32),
              'read_error': bool(valid and code == 1),
              'sample_duration_ticks': end-start if valid else None,
              'counter_hz': 13000000, 'register_reads': 54 if complete else None,
              'register_writes': 0, 'vblank_verified': False,
              'reader_retirement_verified': False, 'gpu_to_display_mapping_verified': False,
              'presentation_authorized': False, 'accelerated_ready': False, 'layers': []}
    if not complete:
        return result
    result['raw_words'] = words
    result['interrupt_enable'], result['interrupt_status'], result['enable'] = words[:3]
    result['roi_size'], result['data_path'], result['source_control'], result['flow'] = words[3:7]
    result['sampled_idle'] = (words[6] & 0x3ff) in (1, 2)
    for index in range(4):
        control, size, offset, pitch, address = words[7+index*5:12+index*5]
        result['layers'].append({'index': index, 'enabled': bool(words[5] & (1 << index)),
            'control': control, 'width': size & 0xfff, 'height': (size >> 16) & 0xfff,
            'destination_x': offset & 0xfff, 'destination_y': (offset >> 16) & 0xfff,
            'pitch_bytes': pitch & 0xffff, 'source_bus_address': address,
            'format_code': (control >> 12) & 15, 'byte_swap': bool(control & (1 << 24)),
            'rgb_swap': bool(control & (1 << 25))})
    # Raw source bus addresses are not CPU physical pointers. The observed
    # register can precede a latch, and equal samples can miss an ABA change.
    return result


def frame_irqs(stages, observation, identity):
    """OVL event delivery is not a panel/vblank or buffer-retirement receipt."""
    if 0x320 not in stages:
        return None
    pairs = [stages.get(t, (None, None)) for t in range(0x320, 0x328)]
    valid = all(_wide(a) and _wide(b) for a, b in pairs)
    (code, version), (intid, raw), (first, last), (minimum, maximum), (saved, final), (pol0, pol1), (reg, value), (flags, hz) = pairs
    valid = bool(valid and code < 1 << 32 and version == 1 and intid == 246
                 and final < 1 << 32 and pol0 < 1 << 32 and pol1 < 1 << 32
                 and reg < 1 << 32 and flags <= 15 and hz == 13000000
                 and (code & 255) in (0, 3) and ((code >> 8) & 255) <= 16)
    count = ((code >> 8) & 255) if _wide(code) else None
    timing = bool(valid and count == 16 and 0 < first < last and 0 < minimum <= maximum <= hz
                  and minimum * 15 <= last-first <= maximum * 15 and last-first <= hz)
    restored = bool(valid and flags == 15 and final == saved & 0xffffffff
                    and pol1 == pol0 | (1 << 22))
    source = observation or {}
    qualified = bool(valid and timing and restored and code == 0x1003
                     and raw & 2 and not (raw | (raw >> 32)) & 0x3fe4
                     and source.get('complete') is True and source.get('repeat_equal') is True
                     and source.get('interrupt_enable') == final
                     and identity.get('power_close_confirmed') is True
                     and identity.get('rail_restored_confirmed') is True
                     and (identity.get('tile_clear_probe') or {}).get('raster_boundaries_verified') is True)
    return {'kind':'native-display-frame-irqs', 'status_consistent':valid,
            'code':code, 'result_version':version, 'intid':intid, 'count':count,
            'observed_frame_end_irqs_verified':qualified,
            'configuration_restored':restored, 'counter_hz':hz,
            'first_tick':first, 'last_tick':last, 'minimum_interval_ticks':minimum,
            'maximum_interval_ticks':maximum, 'timing_consistent':timing,
            'raw_status_union':raw & 0xffffffff if _wide(raw) else None,
            'discarded_status_union':raw >> 32 if _wide(raw) else None,
            'inherited_enable':saved & 0xffffffff if _wide(saved) else None,
            'inherited_status':saved >> 32 if _wide(saved) else None,
            'restored_enable':final, 'polarity_before':pol0, 'polarity_active':pol1,
            'last_register':reg, 'last_value':value,
            'vblank_verified':False, 'reader_retirement_verified':False,
            'gpu_to_display_mapping_verified':False, 'presentation_authorized':False,
            'accelerated_ready':False}

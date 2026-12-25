"""Decode session-bound GPU telemetry; never grants rendering or DMA authority."""
PROPERTIES = ('gpu_id', 'l2', 'shader', 'tiler', 'memory', 'mmu', 'as', 'js')


def word(value):
    return type(value) is int and 0 <= value <= 0xffffffff


def wide(value):
    return type(value) is int and 0 <= value < 1 << 64


def summarize(stages, matched):
    if not matched or not any(tag in stages for tag in (0x1ef, 0x200, 0x210, 0x220)):
        return None
    properties = {}
    for i, name in enumerate(PROPERTIES):
        value, reserved = stages.get(0x210+i, (None, None))
        if word(value) and reserved == 0:
            properties[name] = value
    failure, flags = stages.get(0x220, (None, None))
    status_valid = type(failure) is int and 0 <= failure <= 255 and type(flags) is int and 0 <= flags <= 3
    close_error = rail_error = None
    code, version = stages.get(0x221, (None, 1))
    if 0x221 in stages:
        status_valid = (status_valid and type(version) is int and version == 2 and word(code)
                        and code >> 24 == failure
                        and code & 255 == ((flags & 1) << 1 | (flags & 2) >> 1))
        if status_valid:
            close_error, rail_error = (code >> 16) & 255, (code >> 8) & 255
            status_valid = not (close_error and flags & 1 or rail_error and flags & 2)
    # Rail restitution without a closed-domain proof is never coherent.
    status_valid = bool(status_valid and (not flags & 2 or flags & 1))
    complete = (status_valid and failure == 0 and len(properties) == len(PROPERTIES)
                and properties.get('gpu_id') not in (0, 0xffffffff))
    register, value = stages.get(0x222, (None, None))
    result = {'source': 'fresh-native-session', 'gpu_properties': properties,
            'identity_complete': bool(complete), 'result_version': version,
            'status_consistent': status_valid, 'activation_error': failure,
            'close_error': close_error, 'rail_error': rail_error,
            'power_close_confirmed': bool(status_valid and flags & 1),
            'rail_restored_confirmed': bool(status_valid and flags & 2),
            'close_register': register if word(register) and register else None,
            'close_value': value if word(value) and word(register) and register else None,
            'hardware_authenticated': False, 'accelerated_ready': False}
    result['control_probe'] = control_summary(stages, result)
    result['interrupt_probe'] = interrupt_summary(stages, result)
    result['memory_probe'] = memory_summary(stages, result)
    result['dma_probe'] = dma_summary(stages, result)
    result['tile_clear_probe'] = dma_summary(stages, result, pixels=True)
    result['job_interrupt_probe'] = job_interrupt_summary(stages, result)
    result['mmu_fault_probe'] = fault_summary(stages, result)
    result['shader_probe'] = shader_summary(stages, result)
    import scanout_result
    result['display_observation'] = scanout_result.summarize(stages)
    result['display_interrupts'] = scanout_result.frame_irqs(stages,result['display_observation'],result)
    result['display_path'] = scanout_result.path_observation(stages)
    result['display_update'] = scanout_result.update_trial(stages,result)
    import gpu_scanout_result
    result['gpu_scanout'] = gpu_scanout_result.summarize(stages, result)
    import scanout_stream_result
    result['display_stream'] = scanout_stream_result.summarize(stages, result)
    return result


def job_interrupt_summary(stages, identity):
    if 0x2a0 not in stages:return None
    code,version=stages[0x2a0]
    intid,raw=stages.get(0x2a1,(None,None))
    reg,value=stages.get(0x2a2,(None,None))
    before,configured=stages.get(0x2a3,(None,None))
    address,restored=stages.get(0x2a4,(None,None))
    poisoned,closed=stages.get(0x2a5,(None,None))
    valid=(word(code) and type(version)is int and version in (1,2,3)
        and type(intid)is int and intid==292 and type(raw)is int and raw==(2 if version==2 else 1)
        and word(reg) and wide(value) and word(before) and word(configured)
        and configured==(before|16) and type(address)is int and address==0x0c530690
        and type(restored)is int and restored==1
        and type(poisoned)is int and poisoned==0 and type(closed)is int and closed==1)
    pixels=identity.get('tile_clear_probe') or {}
    passed=bool(valid and code==0x603 and pixels.get('raster_boundaries_verified'))
    return {'code':code,'result_version':version,'intid':intid,'raw_status':raw,
        'interrupts':(code>>8)&255 if word(code) else None,
        'last_register':reg if word(reg) else None,'last_value':value if wide(value) else None,
        'error_code':(code>>24)&255 if word(code) else None,
        'restore_error_code':(code>>16)&255 if word(code) else None,
        'job_irq_delivery_and_restore_verified':passed,
        'cpu_delivery_and_route_verified':bool(valid and code==0x603
            and (identity.get('dma_probe') or {}).get('dma_verified')),
        'mmu_irq_verified':False,'permission_fault_verified':False,
        'shader_execution_verified':False,'accelerated_ready':False}


def control_summary(stages, identity):
    if 0x230 not in stages:return None
    code,version=stages[0x230]
    words=[]
    for i in range(21):
        a,b=stages.get(0x240+i,(None,None))
        if not word(a) or not word(b) or i==20 and b!=0:break
        words.extend([a,b] if i<20 else [a])
    complete=(len(words)==41 and identity['identity_complete'] and words[0]==0x60a00002
              and words[:8]==[identity['gpu_properties'][name] for name in PROPERTIES]
              and 0<words[6]<=0xffff and 0<words[7]<=0xffff
              and (words[33]|words[34])!=0 and (words[35]|words[36])!=0 and (words[37]|words[38])!=0)
    passed=bool(word(code) and type(version) is int and version==1 and code==3 and complete)
    reg,value=stages.get(0x231,(None,None))
    return {'result_version':version,'code':code,'properties_complete':bool(complete),
        'properties':words,'two_resets_and_stable_properties':passed,
        'closed_control_cycle':bool(passed and identity['power_close_confirmed'] and identity['rail_restored_confirmed']),
        'last_register':reg if word(reg) else None,'last_value':value if word(value) else None,
        'irq_delivery_verified':False,'dma_verified':False,'accelerated_ready':False}


def interrupt_summary(stages, identity):
    if 0x260 not in stages:return None
    code,version=stages[0x260]
    intid,raw=stages.get(0x262,(None,None))
    valid=word(code) and type(version) is int and version in (1,2) and type(intid) is int and intid==290 and word(raw)
    before,configured=stages.get(0x266,(None,None))
    address,restored=stages.get(0x267,(None,None))
    polarity=(version==2 and word(before) and word(configured) and configured==(before|4)
              and type(address) is int and address==0x0c530690 and type(restored) is int and restored==1)
    control=identity.get('control_probe') or {}
    passed=bool(valid and polarity and code==0x203 and raw==0x100 and control.get('closed_control_cycle'))
    return {'code':code,'result_version':version,'control_irq_intid':intid,'raw_status':raw,
        'interrupts':(code>>8)&255 if valid else None,
        'polarity_configure_and_restore_verified':bool(polarity),
        'control_irq_delivery_and_restore_verified':passed,
        'job_irq_verified':False,'mmu_irq_verified':False,'dma_verified':False,'accelerated_ready':False}


def memory_summary(stages, identity):
    if 0x270 not in stages:return None
    code,version=stages[0x270]
    root,capacity=stages.get(0x272,(None,None))
    features,coherency=stages.get(0x273,(None,None))
    phase,close_phase=stages.get(0x274,(None,None))
    before,config=stages.get(0x275,(None,None))
    valid=(word(code) and type(version)is int and version==1
           and type(root)is int and root==0x48001000 and type(capacity)is int and capacity==16384
           and word(features) and features!=0xffffffff and word(coherency) and coherency!=0xffffffff
           and type(phase)is int and phase==7 and type(close_phase)is int and close_phase in (4,5)
           and type(before)is int and before==0 and type(config)is int and config==0)
    irq=identity.get('interrupt_probe') or {}
    passed=bool(valid and code==0x207 and irq.get('control_irq_delivery_and_restore_verified')
                and identity['power_close_confirmed'] and identity['rail_restored_confirmed'])
    return {'result_version':version,'code':code,'root':root,'private_reservation_bytes':capacity,
        'format':'mali-legacy-4k','mapped_leaf_pages':0,'initial_transtab':before,'initial_transcfg':config,
        'coherency_features':features,'coherency_enable':coherency,'phase':phase,'close_phase':close_phase,
        'empty_address_space_and_revocation_verified':passed,
        'gpu_page_walk_verified':False,'cpu_gpu_visibility_verified':False,
        'mmu_irq_verified':False,'dma_verified':False,'accelerated_ready':False}


def dma_summary(stages, identity, *, pixels=False, base=None):
    if base is None:base=0x290 if pixels else 0x280
    fragment = pixels and base==0x2e0
    if (pixels and base not in (0x290,0x2e0)) or (not pixels and base not in (0x280,0x2c0)):
        raise ValueError('Unknown diagnostic batch')
    if base not in stages:return None
    code,version=stages[base]
    root,capacity=stages.get(base+2,(None,None))
    nonce,_=stages.get(1,(None,None))
    expected=[]
    if wide(nonce):
        expected=[nonce^0x4f47454e47505531, (((nonce<<29)|(nonce>>35))&((1<<64)-1))^0xb8aabacc1f2e3d4c]
    if pixels and expected:
        rgb=((expected[0]>>32)^expected[0])&0xffffff
        expected=[c|(c<<32) for c in (rgb|0xff000000,(rgb^0xffffff)|0xff000000)]
    sampled=fragment and type(version)is int and version==2
    effects=fragment and type(version)is int and version==3
    materials=fragment and type(version)is int and version==4
    vertex=fragment and type(version)is int and version==5
    raster=fragment and type(version)is int and version in (6,7)
    if fragment:
        expected=([0xff00ff00ff00ff00,0xff0000ffff0000ff] if raster else
                  [0x41000000c0800000,0x4210000041a00000] if vertex else
                  [0x267d4225007d4225,0xff00ff00ff00ff00] if materials else
                  [0xff00ff00ff00ff00,0xff856467ff856261] if effects else
                  [0xff58002cff47001f,0xff875900ff765400] if sampled
                  else [0xffff00ffffff00ff]*2)
    pairs=[stages.get(tag,(None,None)) for tag in (base+3,base+4)]
    matches=(len(expected)==2 and all(wide(a) and wide(b) and a==b==expected[i]
                                   for i,(a,b) in enumerate(pairs)))
    if effects:
        maximum=effects_error(stages)
        a,b=pairs[1]
        error=blur_word_error(a,b)
        matches=(all(wide(v) for v in pairs[0]) and pairs[0]==(expected[0],expected[0])
            and wide(b) and b==expected[1] and maximum is not None
            and error is not None and error<=maximum)
    if materials:
        maximum=materials_error(stages)
        # The widened radius-six fixture discards both first glass pixels.
        errors=[material_word_error(a,b,covered) for (a,b),covered in zip(pairs,(3,0))]
        matches=(maximum is not None and all(wide(b) and b==expected[i]
            and errors[i] is not None and errors[i]<=maximum for i,(_,b) in enumerate(pairs)))
    phase_and_jobs,status=stages.get(base+5,(None,None))
    fault_address,reserved=stages.get(base+6,(None,None))
    mismatch_offset,mismatch_expected=stages.get(base+7,(None,None))
    mismatch_observed,mismatch_present=stages.get(base+8,(None,None))
    memory_intact=(wide(mismatch_offset) and mismatch_offset==(1<<64)-1
        and type(mismatch_expected)is int and mismatch_expected==0
        and type(mismatch_observed)is int and mismatch_observed==0
        and type(mismatch_present)is int and mismatch_present==0)
    memory=identity.get('memory_probe') or {}
    layouts=([(19,17,128,256),(4,9,144,0)] if raster else
             [(4,9,144,256),(8,9,144,1024)] if vertex else [(17,17,128,256),(13,19,64,2496)])
    layout_tag=0x2ec if fragment else 0x299
    geometry=(pixels and type(version)is int and (version in (1,2,3,4,5,6,7) if fragment else version==2)
        and stages.get(layout_tag)==tuple((w<<48)|(h<<32)|(s<<16)|o for w,h,s,o in layouts)
        and all(wide(v) for v in stages[layout_tag])
        and (fragment or 0x29a not in stages))
    version_valid=(geometry if fragment else
        (type(version)is int and (version==2 if not pixels else
        (version==1 and 0x299 not in stages and 0x29a not in stages) or geometry)))
    valid=(word(code) and version_valid
        and (not (vertex or raster) or (word(stages.get(base+1,(None,None))[0]) and wide(stages.get(base+1,(None,None))[1])))
        and type(root)is int and root==0x48011000 and type(capacity)is int and capacity==32768
        and wide(phase_and_jobs) and phase_and_jobs==((9<<32)|3)
        and type(status)is int and status==0 and type(fault_address)is int and fault_address==0
        and type(reserved)is int and reserved==0 and matches and memory_intact)
    passed=bool(valid and code==0x30f and memory.get('empty_address_space_and_revocation_verified')
        and memory.get('coherency_features')==0 and memory.get('coherency_enable')==0
        and identity['power_close_confirmed'] and identity['rail_restored_confirmed']
        and (not pixels or (identity.get('dma_probe') or {}).get('dma_verified') is True))
    return {'code':code,'result_version':version,'private_reservation_bytes':capacity,'root':root,
        'mapped_leaf_pages':(134 if version==7 else 10) if raster else 4 if sampled or effects or materials or vertex else 3 if fragment else 2,'job_count':3,'results':pairs,'session_expected_values':expected,
        'diagnostics':dma_diagnostics(stages,base,version,code,pixels=pixels),
        'memory_comparison_intact':memory_intact,
        'tile_clear_verified':passed and pixels and not fragment,
        'raster_boundaries_verified':passed and geometry and not vertex,
        'vertex_output_bounds_verified':passed and geometry and vertex,
        'checked_pixels':(323 if raster else 536 if geometry else 512) if passed and pixels and not vertex else 0,
        'cpu_gpu_readback_and_retirement_verified':passed,'dma_verified':passed,
        'gpu_page_walk_verified':passed,'cpu_gpu_visibility_verified':passed,
        'permission_fault_verified':False,'job_irq_verified':False,'mmu_irq_verified':False,
        'shader_execution_verified':False,'accelerated_ready':False,'hardware_authenticated':False}


def dma_diagnostics(stages, base, version, code, *, pixels):
    """Public failure details, never an admission or a recovery instruction.

    Preserve partial observations without filling missing reads with zero or
    turning an unknown schema into a valid interpretation. Both reports use
    the native dma::Phase order; success remains evaluated separately above.
    """
    versions=(1,2,3,4,5,6,7) if pixels and base==0x2e0 else (1,2) if pixels else (2,)
    if type(version) is not int or version not in versions or not word(code):
        return None
    phases=('admission','l2','shaders','tables','submit','complete-job',
            'flush','retire','verify','complete')
    errors=('none','precondition','clock','transport','timeout','fault','readback','memory')
    progress,status=stages.get(base+5,(None,None))
    phase=progress>>32 if wide(progress) else None
    submitted=progress&0xffffffff if wide(progress) else None
    completed=(code>>8)&255
    error=(code>>24)&255
    cleanup=(code>>16)&255
    register,value=stages.get(base+1,(None,None))
    address,reserved=stages.get(base+6,(None,None))
    offset,expected=stages.get(base+7,(None,None))
    observed,present=stages.get(base+8,(None,None))
    mismatch=None
    if (type(present) is int and present==1 and word(offset) and offset%8==0
            and offset<=32768-8 and wide(expected) and wide(observed) and expected!=observed):
        mismatch={'byte_offset':offset,'expected':expected,'observed':observed}
    # Run::read reserves all-ones for unavailable MMIO; error snapshots also
    # use that sentinel. Keep it unknown, rather than inventing a hardware fault.
    job=status&0xffffffff if wide(status) else None
    mmu=status>>32 if wide(status) else None
    address_known=(wide(address) and address&0xffffffff!=0xffffffff
        and address>>32!=0xffffffff and type(reserved) is int and reserved==0)
    return {
        'phase':phases[phase] if phase is not None and phase<len(phases) else None,
        'phase_code':phase,
        'submitted_jobs':submitted if submitted is not None and submitted<=3 else None,
        'completed_jobs':completed if completed<=3 else None,
        'error_code':error, 'error':errors[error] if error<len(errors) else None,
        'cleanup_error_code':cleanup, 'cleanup_error':errors[cleanup] if cleanup<len(errors) else None,
        'last_register':register if word(register) and register not in (0,0xffffffff) else None,
        'last_value':value if word(register) and register not in (0,0xffffffff)
            and word(value) and value!=0xffffffff else None,
        'job_status':job if job!=0xffffffff else None,
        # Mali JM exception 0x60 is OOM. This is diagnostic only: it cannot
        # grow a heap, resubmit a job or waive failed retirement.
        'job_exception':'out-of-memory' if error==5 and job is not None and job!=0xffffffff and job&255==0x60 else None,
        'mmu_fault':mmu if mmu!=0xffffffff else None,
        'fault_address':address if address_known else None,
        'memory_mismatch':mismatch,
    }


def fault_summary(stages, identity):
    if not any(tag in stages for tag in (0x2b0,0x2b8,0x2d0)):return None
    code,version=stages.get(0x2d0,(None,None))
    intid,raw=stages.get(0x2d1,(None,None))
    reg,value=stages.get(0x2d2,(None,None))
    before,configured=stages.get(0x2d3,(None,None))
    address,restored=stages.get(0x2d4,(None,None))
    poisoned,closed=stages.get(0x2d5,(None,None))
    valid=(word(code) and type(version)is int and version==1
        and type(intid)is int and intid==291 and type(raw)is int and raw==1
        and word(reg) and wide(value) and word(before) and word(configured)
        and configured==before|8 and type(address)is int and address==0x0c530690
        and type(restored)is int and restored==1
        and type(poisoned)is int and poisoned==0 and type(closed)is int and closed==1)
    cases=[]
    for base,kind,target,reason in ((0x2b0,'unmapped-write',0x101000,0xc3),
                                  (0x2b8,'readonly-write',0x102000,0xc8)):
        result,schema=stages.get(base,(None,None))
        register,observed=stages.get(base+1,(None,None))
        status,va=stages.get(base+2,(None,None))
        header,fault_pointer=stages.get(base+3,(None,None))
        phase,submitted=stages.get(base+4,(None,None))
        offset,expected=stages.get(base+5,(None,None))
        changed,present=stages.get(base+6,(None,None))
        mmu=status>>32 if wide(status) else None
        job=status&0xffffffff if wide(status) else None
        header_observed=(word(result) and result&0xe==0xe and wide(header)
            and wide(fault_pointer) and header!=(1<<64)-1 and fault_pointer!=(1<<64)-1)
        header_valid=(wide(header) and wide(fault_pointer)
            and ((header==0 and fault_pointer==0)
                 or (header in (4,0x43) and fault_pointer in (0,target))))
        correct=(word(result) and type(schema)is int and schema==1
            and word(register) and word(observed) and word(mmu) and mmu&0xff==reason
            and mmu&0x300==0x300 and mmu&0xf800==0 and job in (4,0x43)
            and wide(va) and va==target and header_valid
            and type(phase)is int and phase==9 and type(submitted)is int and submitted==1
            and wide(offset) and offset==(1<<64)-1 and type(expected)is int and expected==0
            and type(changed)is int and changed==0 and type(present)is int and present==0)
        cases.append({'case':kind,'code':result,'version':schema,'phase_code':phase,
            'last_register':register,'last_value':observed,'mmu_fault_status':mmu,
            'fault_address':va,'job_status':job,'header':[header,fault_pointer],
            'header_memory_observed':bool(header_observed),
            'header_writeback_observed':header!=0 if header_observed and wide(header) else None,
            'mismatch':{'byte_offset':offset,'expected':expected,'observed':changed} if present==1 else None,
            'fault_and_retirement_verified':bool(correct and result==0x30f)})
    recovery=dma_summary(stages,identity,base=0x2c0)
    passed=bool(valid and code==0x203 and all(c['fault_and_retirement_verified'] for c in cases)
        and (identity.get('dma_probe') or {}).get('dma_verified')
        and (recovery or {}).get('dma_verified'))
    return {'code':code,'version':version,'intid':intid,'raw_status':raw,
        'interrupts':(code>>8)&255 if word(code) else None,
        'last_register':reg,'last_value':value,'cases':cases,'positive_control':recovery,
        'mmu_irq_verified':passed,'unmapped_write_fault_verified':passed,
        'write_permission_fault_verified':passed,'recovery_after_faults_verified':passed,
        'read_permission_fault_verified':False,'execute_permission_fault_verified':False,
        'shader_execution_verified':False,'accelerated_ready':False,'hardware_authenticated':False}


def effects_error(stages):
    """Version 3 receipt: 247 blur pixels, RGB tolerance fixed before the trial.

    This is a bounded native comparison receipt, not authentication. Layer,
    alpha, code, source and guards still require exact comparison separately.
    """
    tolerance,receipt=stages.get(0x2ee,(None,None))
    if (type(tolerance)is int and tolerance==1 and wide(receipt)
            and receipt&0xffffffff==247 and receipt>>32<=1):
        return receipt>>32
    return None


def blur_word_error(observed,expected):
    if not wide(observed) or not wide(expected) or (observed^expected)&0xff000000ff000000:
        return None
    return max(abs(((observed>>shift)&255)-((expected>>shift)&255))
               for shift in (0,8,16,32,40,48))


def materials_error(stages):
    """Schema 4 only: 536 material pixels, at most one active RGBA unit.

    Discarded pixels, padding, source and command bytes remain exact in the
    native comparison. This receipt must not relax any earlier schema.
    """
    tolerance,receipt=stages.get(0x2ef,(None,None))
    if (type(tolerance)is int and tolerance==1 and wide(receipt)
            and receipt&0xffffffff==536 and receipt>>32<=1):
        return receipt>>32
    return None


def material_word_error(observed,expected,covered):
    if not wide(observed) or not wide(expected):return None
    maximum=0
    for lane in range(2):
        a=(observed>>(lane*32))&0xffffffff
        b=(expected>>(lane*32))&0xffffffff
        if not covered&(1<<lane):
            if a!=b:return None
        else:
            maximum=max(maximum,*(abs(((a>>shift)&255)-((b>>shift)&255))
                                  for shift in (0,8,16,24)))
    return maximum


def shader_summary(stages, identity):
    if not any(t in stages for t in range(0x2e0,0x2f3)):return None
    batch=dma_summary(stages,identity,pixels=True,base=0x2e0)
    version=stages.get(0x2e0,(None,None))[1]
    sampled=type(version)is int and version==2
    effects=type(version)is int and version==3
    materials=type(version)is int and version==4
    vertex=type(version)is int and version==5
    raster=type(version)is int and version in (6,7)
    raster_v2=raster and version==7
    heap_bytes=(524288 if raster_v2 else 16384) if raster else 0
    cursors=stages.get(0x2f2)
    cursors_valid=(isinstance(cursors,tuple) and len(cursors)==2
        and all(wide(v) for v in cursors)
        and 0x106000<=cursors[0]<=cursors[1]<=0x106000+heap_bytes) if raster_v2 else cursors is None
    source=sampled or effects or materials or vertex or raster
    pa,va=stages.get(0x2e9,(None,None))
    capacity,unchanged=stages.get(0x2ea,(None,None))
    code_bytes,pixels=stages.get(0x2eb,(None,None))
    code_valid=all(type(v)is int for v in (pa,va,capacity,unchanged,code_bytes,pixels)) and (
        pa==0x48021000 and va==0x103000 and capacity==(557056 if raster_v2 else 49152 if raster else 16384 if source else 12288) and unchanged==1
        and code_bytes==(3456 if raster else 1520 if vertex else 4048 if materials else 2144 if effects else 192)
        and pixels==(323 if raster else 12 if vertex else 536))
    data=stages.get(0x2ed)
    data_valid=(data==(0x48022000,0x101000) and all(wide(v) for v in data)) if source else data is None
    maximum=effects_error(stages) if effects else None
    material_maximum=materials_error(stages) if materials else None
    receipt_valid=((maximum is not None if effects else 0x2ee not in stages)
        and (material_maximum is not None if materials else 0x2ef not in stages)
        and ((stages.get(0x2f0)==(1,432) and all(wide(v) for v in stages[0x2f0])) if vertex else 0x2f0 not in stages)
        and ((stages.get(0x2f1)==(2 if raster_v2 else 1,(heap_bytes<<32)|144) and all(wide(v) for v in stages[0x2f1])) if raster else 0x2f1 not in stages)
        and cursors_valid)
    events=identity.get('job_interrupt_probe') or {}
    irq=(events.get('cpu_delivery_and_route_verified') and events.get('result_version')==(3 if raster else 2 if vertex else 1))
    passed=bool(batch and batch['vertex_output_bounds_verified' if vertex else 'raster_boundaries_verified']
        and code_valid and data_valid and receipt_valid and irq)
    return {'result_version':version, 'batch':batch, 'code_address':pa, 'code_virtual_address':va,
        'code_reservation_bytes':capacity, 'code_bytes':code_bytes,
        'code_and_guards_unchanged':(unchanged==1 if type(unchanged)is int and unchanged in (0,1) else None),
        'checked_pixels':(323 if raster else 536) if passed and not vertex else 0, 'shader_execution_verified':passed,
        'checked_vertices':(4 if raster else 12) if passed and (vertex or raster) else 0,
        'instanced_vertex_execution_verified':passed and vertex,
        'vertex_components_verified':(144 if raster else 432) if passed and (vertex or raster) else 0,
        'tiler_verified':passed and raster,
        'tiler_workspace_bounds_verified':passed and raster,
        'tiler_heap_bytes':heap_bytes,
        # Cursor occupancy after completion, not an unobserved peak/minimum.
        'tiler_heap_used_after_retirement':heap_bytes-(cursors[1]-cursors[0]) if raster_v2 and cursors_valid and passed else None,
        'texture_sampling_verified':passed and (sampled or effects or materials),
        'varyings_and_ubo_verified':passed and source,
        'compositor_effects_verified':passed and effects,
        'clipping_opacity_verified':passed and effects,
        'horizontal_blur_verified':passed and effects,
        'blur_rgb_tolerance':1 if effects else None,
        'blur_max_rgb_error':maximum,
        'rounded_gradient_verified':passed and materials,
        'glass_refraction_verified':passed and materials,
        'material_rgba_tolerance':1 if materials else None,
        'material_max_rgba_error':material_maximum,
        'readonly_source_address':data[0] if source and data_valid else None,
        'job_irq_verified':bool(irq), 'scanout_verified':False, 'accelerated_ready':False}

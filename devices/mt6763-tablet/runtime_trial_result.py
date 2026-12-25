"""Public full-runtime episode. A bounded pass is not a permanent admission."""
HZ = 13_000_000


def phase_lights(stages, records, limit_seconds=45):
    """Retain ordering: the restart cover must not replace the wake sample.

    Only transitions before the restart request belong to the three windows.
    Every light transition in the sleep/wake windows is checked, so choosing
    the first matching value cannot hide an early wake or a later blackout.
    """
    from observations import RECORD
    from device_support.probe_session import MAX_TRACE_RECORDS
    if (not isinstance(records,list) or not 1<=len(records)<=MAX_TRACE_RECORDS
            or any(not isinstance(r,str) or RECORD.fullmatch(r) is None for r in records)):
        return None
    timeline=[tuple(int(v,16) for v in RECORD.fullmatch(r).groups()) for r in records]
    if {tag:(a,b) for tag,a,b in timeline}!=stages:
        return None
    boundaries=[]
    for event in (0x491,0x492,0x493):
        found=[i for i,(tag,_,_) in enumerate(timeline) if tag==event]
        if len(found)!=1:return None
        boundaries.append(found[0])
    if boundaries!=sorted(set(boundaries)):return None
    all_lights=[(i,tag,a,b) for i,(tag,a,b) in enumerate(timeline) if tag in (0x49a,0x49b,0x49c)]
    if (any(a not in (0,1) or not 0<b<limit_seconds*HZ for _,_,a,b in all_lights)
            or any(a[3]>=b[3] for a,b in zip(all_lights,all_lights[1:]))):
        return None
    lights=[]
    for phase,(start,end) in enumerate(zip((-1,*boundaries),boundaries)):
        window=[(tag,a,b) for i,tag,a,b in all_lights if start<i<end]
        if not window or any(tag!=0x49a+phase for tag,_,_ in window):return None
        if phase and len(window)!=1:return None
        _,on,at=window[-1]
        if on!=(phase!=1):return None
        lights.append((on,at))
    return lights


def summarize(stages, matched, records=None):
    if matched is not True:
        return None
    if any(tag in stages for tag in (0xe0,0xe1,0xe2,0xe3)):
        from observations import RECORD
        from device_support.probe_session import MAX_TRACE_RECORDS
        raw=[tuple(int(v,16) for v in RECORD.fullmatch(r).groups())
             for r in records or [] if isinstance(r,str) and RECORD.fullmatch(r)]
        faults=[(tag,a,b) for tag,a,b in raw if 0xe0<=tag<=0xe3]
        coherent=bool(isinstance(records,list) and 1<=len(records)<=MAX_TRACE_RECORDS
                      and len(raw)==len(records) and {t:(a,b) for t,a,b in raw}==stages
                      and len(faults)==len({t for t,_,_ in faults}))
        fault={'kind':'malformed-fatal-report'}
        if coherent:
            if [t for t,_,_ in faults]==[0xe3]:
                _,source,site=faults[0]
                fault={'kind':'panic','source_id':f'{source:016x}',
                       'line':site>>32,'column':site&0xffffffff}
            elif [t for t,_,_ in faults]==[0xe1,0xe2] and faults[1][2]==0:
                fault={'kind':'exception','syndrome':faults[0][1],
                       'pc':faults[0][2],'address':faults[1][1]}
            elif [t for t,_,_ in faults]==[0xe0] and faults[0][1] in (1,2) and faults[0][2]==0:
                fault={'kind':'boot-contract','mapped':faults[0][1]==2}
        # A fatal record always defeats any earlier affirmative milestones.
        # Even malformed/duplicate evidence cannot promote a failed run.
        return {'kernel_fault':fault,'runtime_verified':False,'retirement_verified':False,
                'native_charging_qualified':False,'user_volume_available':False,
                'installation_admitted':False}
    if 0x4fe in stages:
        from observations import RECORD
        raw=[tuple(int(v,16) for v in RECORD.fullmatch(r).groups())
             for r in records or [] if isinstance(r,str) and RECORD.fullmatch(r)]
        # The reset marker never substitutes for a normal service/charger
        # closure. Keep the error and preceding public checkpoint for diagnosis.
        errors=[{'stage':t,'a':a,'b':b} for t,a,b in raw if t in (0x480,0x481,0x482,0x483,0x4e1,0x498)]
        previous=next(({'stage':t,'a':a,'b':b} for t,a,b in reversed(raw) if t!=0x4fe),None)
        return {'forced_return':{'errors':errors,'previous':previous},
                'runtime_verified':False,'retirement_verified':False,
                'native_charging_qualified':False,'user_volume_available':False,
                'installation_admitted':False}
    if 0x490 not in stages:
        return None
    def pair(tag):
        v=stages.get(tag)
        return v if isinstance(v,(tuple,list)) and len(v)==2 and all(type(n)is int and 0<=n<1<<64 for n in v) else None
    def signed(n): return n if n<1<<63 else n-(1<<64)
    def exact(tag,want): return pair(tag) is not None and tuple(pair(tag))==want
    version=pair(0x490)
    extended=version==(4,660)
    closure=version==(5,90)
    owned=extended or closure
    limit=660 if extended else 90 if closure else 45
    guarded=version in ((3,45),(4,660),(5,90))
    headless=version in ((2,45),(3,45),(4,660),(5,90))
    valid=version in ((1,45),(2,45),(3,45),(4,660),(5,90))
    recovery_guard=None
    if guarded or any(t in stages for t in (0x4e0,0x4e1,0x4e2)):
        from observations import RECORD
        timeline=[tuple(int(v,16) for v in RECORD.fullmatch(r).groups()) for r in records or []
                  if isinstance(r,str) and RECORD.fullmatch(r)]
        transitions=[(i,a,b)for i,(tag,a,b)in enumerate(timeline)if tag==0x4e0]
        final_guard=[i for i,(tag,_,_)in enumerate(timeline)if tag==0x4e2]
        shutdown=[i for i,(tag,_,_)in enumerate(timeline)if tag==0x493]
        charge_only=[i for i,(tag,_,_)in enumerate(timeline)if tag==0x4d1]
        # Actual RTC ticks, not elapsed phase timestamps: preserve ordering
        # without subtracting a boot offset guessed by the host.
        verified=bool(guarded and [a for _,a,_ in transitions]==[1,0,1]
                      and len(final_guard)==len(shutdown)==len(charge_only)==1
                      and exact(0x4e2,(1,0)) and 0x4e1 not in stages
                      and transitions[0][0]<shutdown[0]<transitions[1][0]<charge_only[0]<transitions[2][0]<final_guard[0]
                      and all(0<=a[2]<b[2]<(1<<64) for a,b in zip(transitions,transitions[1:])))
        valid &= verified
        recovery_guard={'owned_latch_cycle_verified':verified,'armed_before_report':exact(0x4e2,(1,0)),
                        'independent_watchdog_return_verified':False,'error':pair(0x4e1)}
    events=[pair(t) for t in (0x491,0x492,0x493)]
    ordered=bool(all(events) and all(due<=e[0]<=due+1_000_000 for due,e in zip((180_000_000,360_000_000,540_000_000) if extended else (8_000_000,18_000_000,26_000_000),events))
                 and 0<events[0][1]<=events[1][1]<=events[2][1])
    final,graphics=pair(0x494),pair(0x495)
    publication_timing=None
    if any(tag in stages for tag in (0x4d3,0x4d4,0x4d5)):
        totals,limits=pair(0x4d3),pair(0x4d4)
        from observations import RECORD
        tags=[int(RECORD.fullmatch(r).group(1),16) for r in records or []
              if isinstance(r,str) and RECORD.fullmatch(r)]
        consistent=bool(totals and limits and graphics and all(tags.count(t)==1 for t in (0x4d3,0x4d4)))
        boundary=pair(0x4d5)
        if 0x4d5 in stages:
            consistent &= bool(boundary in ((0,2),(1,2)) and tags.count(0x4d5)==1)
        if consistent:
            count,total=totals;low,high=limits
            consistent=bool(graphics[0]<=count<=100_000 and 0<=low<=high<limit*HZ
                            and low*count<=total<=high*count
                            and (count>0 or (total,low,high)==(0,0,0)))
        valid &= consistent
        if consistent:
            publication_timing={'count':count,'total_ticks':total,'min_ticks':low,'max_ticks':high,
                                'min_us':low/13,'max_us':high/13,
                                'mean_us':total/(13*count) if count else None,
                                'scope':('render-completion-to-frame-boundary-address-publication'
                                         if boundary==(1,2) else 'switch-request-to-confirmed-ovl-restart'),
                                'fresh_eofs_before_publication':1 if boundary==(1,2) else 0,
                                'fresh_eofs_after_publication':2,
                                'panel_blackout_measured':False}
    closed=bool(final and final[0]&6==6 and exact(0x497,(1,0)) and graphics and graphics[1]==8)
    completed=bool(final and tuple(final)==(15,4 if headless else 3) and ordered and graphics and graphics[0]>=events[-1][1])
    lights=phase_lights(stages,records,limit) or [None]*3
    lit=bool(all(lights) and [x[0] for x in lights]==[1,0,1]
             and 0<lights[0][1]<lights[1][1]<lights[2][1]<limit*HZ
             and ((179*HZ<=lights[2][1]-lights[1][1]<=181*HZ) if extended else (9*HZ<=lights[2][1]-lights[1][1]<=11*HZ)))
    headless_verified=False
    if headless:
        # Version 2 enters the actual terminal supervisor after shutdown.
        # A new phase marker alone cannot substitute for ordered entry/exit.
        light,end=pair(0x49d),pair(0x4d2)
        headless_verified=bool(lit and light and light[0]==0 and (540 if extended else 26)*HZ<=light[1]<(550 if extended else 36)*HZ
                               and end and (60_000_000 if extended else 8_000_000)<=end[0]<=(61_000_000 if extended else 9_000_000) and end[1]==1)
        if headless_verified:
            from observations import RECORD
            tags=[int(RECORD.fullmatch(r).group(1),16) for r in records]
            required=(0x493,0x4d1,0x49d,0x4d2,0x494)
            indices=[tags.index(t) for t in required if tags.count(t)==1]
            headless_verified=(len(indices)==len(required) and indices==sorted(indices)
                               and pair(0x4d1) is not None and pair(0x4d1)[0]==1)
        lights.append(light)
    counts,initial,last,charger=map(pair,(0x4c0,0x4c1,0x4c2,0x4c3))
    charge_closed=bool(initial and last and initial[0]==last[0] and not (last[0]>>8)&0x10
                      and initial[1]<1<<32 and last[1]<1<<32 and last[1]>>24==0x3c
                      and charger and tuple(charger)==(3,0))
    charge_continuity=bool(counts and (580 if extended else 28 if headless else 20)<=counts[0]<=(650 if extended else 45 if headless else 40)
                           and (50 if extended else 2)<=counts[1]<=(70 if extended else 5 if headless else 4))
    windows=[]; healthy=True; previous=0
    for i,name in enumerate(('awake','sleep','wake')+(('charge-only',) if headless else ())):
        values=[pair(0x4a0+i*8+j) for j in range(5)]
        if not all(values):
            valid=False;continue
        count,first=values[0];end,v=values[1];low,high=v&65535,v>>16
        tmin,tmax=map(signed,values[2]);imin,imax=map(signed,values[3]);total=signed(values[4][0])
        consistent=bool((160 if extended and i<3 else 50 if extended else 4)<=count<=(256 if extended else 32) and previous<first<end<limit*HZ and end-first>=(170 if extended and i<3 else 50 if extended else 3)*HZ
                        and v<1<<32 and values[4][1]==0 and imin*count<=total<=imax*count
                        and (not lights[i] or first>=lights[i][1]))
        valid &= consistent
        healthy &= bool(3120<=low<=high<=4250 and 6<=tmin<=tmax<=44 and -2_000_000<=imin<=imax<=600_000)
        controller=None;full_maintained=False
        status_tag=0x4a0+i*8+5
        if status_tag in stages:
            status=pair(status_tag)
            # AND/OR cover every fresh sample, including a transient fault or
            # mixed active/terminated state. Duplicates and omitted samples
            # cannot establish a full battery maintained from external power.
            from observations import RECORD
            tags=[int(RECORD.fullmatch(r).group(1),16) for r in records or []
                  if isinstance(r,str) and RECORD.fullmatch(r)]
            consistent_status=bool(status and status[1]==count and tags.count(status_tag)==1
                                   and status[0]<1<<25)
            if consistent_status:
                a,o,f,connected=(status[0]>>n&255 for n in (0,8,16,24))
                consistent_status=bool(a&o==a and a&4 and not o&2 and f==0 and connected==1
                                       and a&0xe0==o&0xe0 and a>>5 in (1,2,3,5,6))
                controller={'status_and':a,'status_or':o,'fault_or':f,'input_valid':connected==1}
                # Native REG04=0x58 gives 4200mV with a 120mV recharge
                # hysteresis; REG03=0 sets 60mA termination. This is a distinct
                # full/maintained state, never a positive charging claim.
                full_maintained=bool(consistent_status and a&0x18==0x18 and o&0x18==0x18
                                      and 4080<=low<=high<=4250 and -60_000<=imin<=imax<=60_000)
            valid &= consistent_status
        previous=end
        windows.append({'phase':name,'samples':count,'first_ticks':first,'last_ticks':end,
                        'voltage_mv':[low,high],'temperature_c':[tmin,tmax],
                        'current_ua':[imin,imax],'mean_current_ua':total//count if count else None,
                        'net_charge_observed':imin>10_000,'charger_state':controller,
                        'full_charge_maintained':full_maintained})
    dark_charge=bool(len(windows)>1 and windows[1]['net_charge_observed'])
    dark_power=bool(len(windows)>1 and (windows[1]['net_charge_observed'] or windows[1]['full_charge_maintained']))
    if headless:
        headless_verified &= bool(len(windows)==4 and (windows[3]['net_charge_observed'] or windows[3]['full_charge_maintained']))
    errors_absent=all(tag not in stages for tag in (0x372,0x480,0x481,0x482,0x483,0x498,0x4e1))
    passed=bool(valid and healthy and closed and completed and lit and charge_closed and charge_continuity
                and dark_power and errors_absent and (not headless or headless_verified))
    volume_verified=exact(0x1a0,(1,0)) and pair(0x1a1) is not None
    closed_service=exact(0x4f2,(1,0))
    if owned:
        from observations import RECORD
        tags=[int(RECORD.fullmatch(r).group(1),16) for r in records or [] if isinstance(r,str) and RECORD.fullmatch(r)]
        closure_stages=(0x493,0x4f2,0x4d1,0x4d2,0x494)
        order=[tags.index(t) for t in closure_stages if tags.count(t)==1]
        gap=pair(0x4f1)
        passed &= bool(volume_verified and closed_service and exact(0x4f0,(3,90) if closure else (1,660))
            and gap and gap[1]==(34 if closure else 600) and 0<gap[0]<=3*HZ
            and all(tags.count(t)==1 for t in (0x1a0,0x1a1,0x4f0,0x4f1))
            and tags.index(0x1a0)<tags.index(0x4f2) and tags.index(0x1a1)<tags.index(0x4f2)
            and len(order)==len(closure_stages) and order==sorted(order))
    trace_timing=None
    if 0x485 in stages or 0x486 in stages:
        commits,timing=pair(0x485),pair(0x486)
        from observations import RECORD
        tags=[int(RECORD.fullmatch(r).group(1),16) for r in records or []
              if isinstance(r,str) and RECORD.fullmatch(r)]
        consistent=bool(commits and timing and tags.count(0x485)==tags.count(0x486)==1
                        and 0<commits[0]<(1<<64)//94 and commits[1]==commits[0]*94
                        and 0<timing[0]<limit*HZ and timing[1]==HZ)
        valid &= consistent;passed &= consistent
        if consistent:
            trace_timing={'commits':commits[0],'retained_bytes_written':commits[1],
                          'maximum_commit_ticks':timing[0],'maximum_commit_us':timing[0]*1_000_000/HZ,
                          'scope':'IRQ-masked-retained-console-commit','allocation':False}
    inputs=[]
    for i,name in enumerate(('awake','sleep','wake')):
        touches,buttons=pair(0x4c8+i*2),pair(0x4c9+i*2)
        if touches and buttons:
            inputs.append({'phase':name,'touch_downs':touches[0],'touch_releases':touches[1],
                           'system_buttons':buttons[0],'last_input_ticks':buttons[1]})
    return {'schema':1,'kind':'native-full-runtime-trial','status_consistent':bool(valid),
            'runtime_verified':passed and not closure,'closure_diagnostic':closure,'lifecycle_completed':completed,'retirement_verified':closed and charge_closed,
            'sleep_wake_verified':lit,'windows':windows,'display_accepted_frames':graphics[0] if graphics else None,
            'charger_samples':counts[0] if counts else None,'watchdog_feeds':counts[1] if counts else None,
            'charger_state_restored':charge_closed,'charger_continuity_verified':charge_continuity,
            'headless_charge_verified':bool(headless_verified),'episode_version':version[0] if version else None,
            'dark_charge_observed':dark_charge,'dark_external_power_maintained':dark_power,
            'inputs':inputs,'lifecycle_error':pair(0x498),
            'native_charging_qualified':False,'installation_admitted':False,'user_volume_available':bool(owned and volume_verified),
            'extended':extended,'store_shutdown_verified':bool(owned and closed_service),
            'maximum_sample_gap_ticks':pair(0x4f1)[0] if owned and pair(0x4f1) else None,
            'physical_fps':None,'graphics_start_error':pair(0x372),
            'publication_timing':publication_timing,
            'recovery_guard':recovery_guard,
            'charger_error':pair(0x480),'charger_transport_error':pair(0x481),
            'metrology_error':pair(0x482),'metrology_phase':pair(0x483),
            'metrology_poll_gap_ticks':pair(0x484),'trace_commit_timing':trace_timing}

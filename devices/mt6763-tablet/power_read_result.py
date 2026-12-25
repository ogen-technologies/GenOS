"""Bounded native sensor transport; no calibration/charge/protection grant."""


def summarize(stages,matched):
    if matched is not True or 0x3c0 not in stages:return None
    def pair(tag):
        value=stages.get(tag)
        return value if isinstance(value,(list,tuple))and len(value)==2 and all(type(n)is int and 0<=n<1<<64 for n in value)else None
    head,cal,counts,owner,error,grant,elapsed=(pair(t)for t in range(0x3c0,0x3c7))
    version=head[0]if head else None
    supply_count=pair(0x3e8)if version==2 else (0,0)
    valid=bool(all(v is not None for v in (head,cal,counts,owner,error,grant,elapsed))
        and tuple(head)in ((1,3),(2,3)) and tuple(cal)==(100,930) and max(counts)<=3 and counts[1]<=counts[0]
        and owner[0]<1<<32 and owner[1]<=1 and error[1]in (0,1,*range(0x100,0x107))
        and tuple(grant)==(0,0) and elapsed[0]<20*13_000_000 and elapsed[1]==0
        and supply_count is not None and supply_count[0]<=counts[1] and supply_count[1]==0)
    rows=[];partial_voltage=[];partial_thermistor=[];supplies=[]
    if valid:
        for index in range(3):
            value=pair(0x3f0+index)
            if index>=supply_count[0]:
                if 0x3f0+index in stages:valid=False
                continue
            if value is None or max(value)>0xffff or value[0]&0xf000!=0x8000:
                valid=False;continue
            supplies.append({'index':index,'raw':value[0],'request_before':value[1],
                             'reference_mv':(value[0]&0xfff)*3600//4096})
    if valid:
        for base,output in ((0x3e0,partial_voltage),(0x3e4,partial_thermistor)):
            for index in range(3):
                value=pair(base+index)
                if base+index not in stages:continue
                if (value is None or max(value)>0xffff or not value[0]&0x8000
                        or base==0x3e4 and value[0]&0x7000):
                    valid=False;continue
                output.append({'index':index,'raw':value[0],'request_before':value[1]})
        if (len(partial_voltage)not in (counts[0],min(counts[0]+1,3))
                or len(partial_thermistor)!=counts[0]
                or any([v['index']for v in values]!=list(range(len(values)))
                       for values in (partial_voltage,partial_thermistor))):valid=False
        if error[1]==0 and (tuple(counts)!=(3,3)or error[0]!=0
                            or version==2 and supply_count[0]!=3
                            or 0x3c7 in stages or 0x3c8 in stages):valid=False
        if error[1]==1 and (tuple(counts)!=(0,0)or partial_voltage or partial_thermistor):valid=False
    if valid:
        last_adc=0;last_current=0
        for index in range(3):
            adc,current,control,time=(pair(0x3d0+index*4+n)for n in range(4))
            if index>=counts[0]:
                if any(0x3d0+index*4+n in stages for n in range(4)):valid=False
                continue
            if adc is None or adc[0]>=1<<32 or adc[1]>=1<<32:valid=False;continue
            voltage,therm=adc[0]&0xffff,adc[0]>>16
            if not voltage&0x8000 or not therm&0x8000 or therm&0x7000:valid=False;continue
            if (tuple(pair(0x3e0+index)or())!=(voltage,adc[1]&0xffff)
                    or tuple(pair(0x3e4+index)or())!=(therm,adc[1]>>16)):
                valid=False;continue
            row={'voltage_adc_raw':voltage,'thermistor_adc_raw':therm,
                 'voltage_reference_mv':(voltage&0x7fff)*5400//32768,
                 'thermistor_reference_mv':(therm&0xfff)*3600//4096,
                 'battery_request_before':adc[1]&0xffff,'thermistor_request_before':adc[1]>>16,
                 'temperature_deci_c':None,'physical_calibration_qualified':False}
            if index<len(supplies):
                row.update(thermistor_supply_raw=supplies[index]['raw'],
                           thermistor_supply_reference_mv=supplies[index]['reference_mv'])
            if index<counts[1]:
                if (current is None or control is None or time is None or current[0]>0xffff
                        or max(control)>0xffff or control[0]!=control[1] or control[0]&0x800f
                        or not last_adc<time[0]<=time[1]<=elapsed[0]
                        or time[1]<=last_current):valid=False;continue
                last_adc,last_current=time
                word=current[0];magnitude=word if word<0x8000 else word^0xffff
                expected=(magnitude*314331//100000)*930//1000*100
                if word>=0x8000:expected=-expected
                signed=current[1]if current[1]<1<<63 else current[1]-(1<<64)
                if signed!=expected:valid=False;continue
                row.update(current_raw=word,current_reference_ua=signed,
                           initial_gauge_control=control[0],final_gauge_control=control[1],
                           adc_elapsed_ticks=time[0],current_elapsed_ticks=time[1])
            elif any(0x3d0+index*4+n in stages for n in (1,2,3)):valid=False;continue
            rows.append(row)
        if (valid and counts[1]and counts[1]==counts[0]
                and rows[-1]['adc_elapsed_ticks']>rows[0]['current_elapsed_ticks']):
            valid=False
    passed=bool(valid and version==2 and tuple(counts)==(3,3)and supply_count[0]==3
                and tuple(error)==(0,0) and owner[1]==1 and owner[0]&0xc0==0xc0)
    return {'schema':1,'kind':'native-read-only-power-metrology','status_consistent':valid,
            'result_version':version,'gauge_control_address':0x508 if version==2 else 0x56c,
            'measurements_verified':passed,'adc_samples':counts[0]if valid else None,
            'current_samples':counts[1]if valid else None,'samples':rows if valid else [],
            'partial_voltage_samples':partial_voltage if valid else [],
            'partial_thermistor_samples':partial_thermistor if valid else [],
            'thermistor_supply_samples':supplies if valid else [],
            'gauge_error_phase':pair(0x3c7)[0]if pair(0x3c7)else None,
            'gauge_error_control':pair(0x3c7)[1]if pair(0x3c7)else None,
            'adc_error_phase':pair(0x3c8)[0]if pair(0x3c8)else None,
            'adc_error_raw':pair(0x3c8)[1]if pair(0x3c8)else None,
            'error_phase':error[0]if valid else None,'error':error[1]if valid else None,
            'elapsed_ticks':elapsed[0]if valid else None,'timer_hz':13_000_000,
            'physical_calibration_qualified':False,'native_charging_qualified':False,
            'native_protections_qualified':False,'installation_admitted':False,
            'charger_settings_written':False,'hardware_authenticated':False,'user_volume_available':False}

"""Only fresh, session-bound status/performance evidence is presented."""
def summarize(stages,matched):
    if not matched:return None
    utc,error=stages.get(0x1c0,(None,None));voltage,external=stages.get(0x1c1,(None,None))
    clock_diagnostic,_=stages.get(0x1c4,(None,None))
    mask,_=stages.get(0x1b0,(None,None));count,window=stages.get(0x1b2,(0,0))
    render,scale=stages.get(0x1b3,(None,None));present,frames=stages.get(0x1b4,(None,None))
    level,estimated=stages.get(0x1c3,(None,None));panel,panel_error=stages.get(0x1c2,(None,None))
    panel_valid=(panel_error==0 and isinstance(panel,int)and 0<=panel<512 and 1<=panel&255<=100)
    timing=bool(0<count<=120 and window>0 and all(isinstance(v,int)and 0<=v<=60_000_000 for v in (render,scale,present)))
    return {'utc_seconds':utc if error==0 and isinstance(utc,int)and 0<utc<=0xffffffff else None,
            'rtc_error':error,'rtc_diagnostic':clock_diagnostic,'battery_millivolts':voltage if isinstance(voltage,int)and 2500<=voltage<=4600 else None,
            'external_power':bool(external)if external in (0,1)else None,
            'battery_percent':level if estimated==1 and isinstance(level,int)and 0<=level<=100 else None,
            'battery_estimated':estimated==1,
            'backlight':{'on':bool(panel&256)if panel_valid else None,'brightness':panel&255 if panel_valid else None,
                         'error':panel_error,'physical_light_observed':False},
            'scanout_target_mask':mask if mask in range(1,8)else None,
            'cpu_render_timing':{'sample_count':count,'window_us':window,'render_mean_us':render,'scale_mean_us':scale,
                'scanout_copy_mean_us':present,'presentation_count':frames,'vsync_measured':False}if timing else None,
            'source':'fresh-native-session','hardware_fuel_gauge_calibrated':False}

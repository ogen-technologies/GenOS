"""Bounded full-runtime episode and telemetry models; no device access."""
import subprocess
import port


def run():
    command=['cargo','test',*port.kit_arguments(),'--test','runtime_trial']
    result=subprocess.run(command,capture_output=True,check=True,timeout=120)
    expected=('repeated_projections_do_not_invent_samples_or_hide_negative_current',
              'invalid_time_phase_sensor_and_exhaustion_are_sticky',
              'extended_observation_retains_every_sample_and_the_worst_gap_in_fixed_memory',
              'charger_window_preserves_transient_faults_and_mixed_charge_states')
    if (any(('test '+name+' ... ok').encode() not in result.stdout for name in expected)
            or b'0 failed; 0 ignored;' not in result.stdout):
        raise ValueError('Complete runtime telemetry coverage required')
    command=['cargo','test','--offline','--locked','--manifest-path',
             str(port.ROOT/'devices/lab-agent/Cargo.toml'),'--target-dir',str(port.CACHE/'lab-agent'),
             '--lib','runtime::tests']
    result=subprocess.run(command,capture_output=True,check=True,timeout=120)
    if b'test result: ok. 3 passed; 0 failed; 0 ignored;' not in result.stdout:
        raise ValueError('Complete runtime phase/deadline coverage required')
    return {'episode_events':['sleep','wake','shutdown-to-charge-only'],'at_seconds':[8,18,26],
            'charge_only_seconds':8,
            'episode_deadline_seconds':32,'boot_deadline_seconds':45,'telemetry_bytes_max':256,
            'storage_available':False,'device_mutations':False,
            'extended_episode':{'at_seconds':[180,360,540],'charge_only_seconds':60,
                                'boot_deadline_seconds':660,'samples_per_window_max':256,
                                'storage_authority':'separate-owned-volume-installation-contract'}}

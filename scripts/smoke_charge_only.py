#!/usr/bin/env python3
"""Actual supervisor headless charging on disposable QEMU; no physical USB."""
import argparse
import os
import time
from build_kernel import build
from display_profiles import resolve
from smoke import Guest, GuestUi
from smoke_system_power import drain


def run(gic):
    for mode in ('charge-only-selftest','charge-boot-selftest','charge-unplug-selftest'):
        build(gic,features=[mode],screen='480x800',lint=True)
        image=build(gic,features=[mode],screen='480x800')
        guest=Guest(image,f'{mode}-gic{gic}',gic,allow_reboot=True)
        try:
            if mode=='charge-only-selftest':
                guest.wait('BOOT_READY',30)
                guest.send('unlock','OK')
                guest.qmp('send-key',{'keys':[{'type':'qcode','data':'f12'}],'hold-time':900})
                guest.wait('POWER_MENU: Some(Menu)',5)
                time.sleep(.5)
                ui=GuestUi(guest,resolve('480x800'))
                ui.click(156,312,'POWER_MENU: Some(Confirm(Shutdown))')
                ui.click(240,410,'POWER_MENU: Some(Preparing(Shutdown))')
                guest.wait('SYSTEM_POWER: prepared Shutdown',10)
            guest.wait('CHARGE_ONLY: ready / storage closed / display retired',15)
            if mode=='charge-unplug-selftest':
                assert drain(guest,15)==0
                assert b'CHARGE_ONLY: prepared Shutdown' in guest.output
                assert b'BOOT_READY' not in guest.output
            else:
                guest.screenshot(f'{mode}-gic{gic}-dark',(480,800),expect_blank=True)
                guest.cursor=len(guest.output)
                # Short key release must not resurrect the old application UI.
                guest.qmp('send-key',{'keys':[{'type':'qcode','data':'f12'}],'hold-time':100})
                time.sleep(.3)
                guest.qmp('send-key',{'keys':[{'type':'qcode','data':'f12'}],'hold-time':900})
                guest.wait('CHARGE_ONLY: prepared Restart',10)
                if mode=='charge-only-selftest':
                    guest.wait('BOOT_READY',30)
                    assert guest.output.count(b'BOOT_READY')==2
                    assert b'locked=true' in guest.status()
                else:
                    guest.wait('CHARGE_ONLY: ready',30)
                    assert b'BOOT_READY' not in guest.output
                    assert b'ENTROPY:' not in guest.output
                    assert b'EL0:' not in guest.output
            for error in (b'KERNEL PANIC',b'UNHANDLED EXCEPTION',b'maintenance fault'):
                assert error not in guest.output,guest.output.decode(errors='replace')
            print(f'PASS {mode} GICv{gic}: headless entry, bounded input, physical PSCI handoff',flush=True)
        finally:guest.close()


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--gic',type=int,choices=(2,3),default=3)
    args=p.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        p.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable QEMU only')
    run(args.gic)

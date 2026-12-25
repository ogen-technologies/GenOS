"""Reversible LK charger-boot policy lease, only for an owned laboratory run.

The saved LK oracle identifies exactly `oem off-mode-charge 0|1`. This modifies
one bootloader environment setting, not the bootloader executable. Record intent
first, read back each transition, and restore the initial value after the trial.
"""
from device_support.fastboot import checked_reply


def value(transport):
    result=transport.getvar('off-mode-charge')
    if result not in ('0','1'):raise ValueError('Unknown charger boot policy')
    return result


def set_value(transport,target):
    if target not in ('0','1'):raise ValueError('Invalid charger policy target')
    reply=checked_reply(transport.run(['oem','off-mode-charge',target],timeout=10))
    if any(x in reply.lower()for x in ('unknown argument','not support','failed')) or value(transport)!=target:
        raise RuntimeError('Charger boot policy was not acknowledged/read back')


def acquire(journal,transport):
    previous=journal.data.get('usb_boot_policy',{})
    if previous.get('pending') is True:raise ValueError('Restore the previous USB boot policy before another trial')
    original=value(transport)
    lease={'schema':1,'original':original,'target':'0','pending':True,'set_acknowledged':False}
    journal.event(journal.data['phase'],usb_boot_policy=lease)
    if original!='0':set_value(transport,'0')
    journal.event(journal.data['phase'],usb_boot_policy={**lease,'set_acknowledged':True})


def restore(journal,transport):
    lease=journal.data.get('usb_boot_policy',{})
    if lease.get('pending') is not True:return
    original=lease.get('original')
    if lease.get('schema')!=1 or original not in ('0','1') or lease.get('target')!='0':
        raise ValueError('Exact saved charger boot policy required for restoration')
    observed=value(transport)
    if observed!=original:set_value(transport,original)
    journal.event(journal.data['phase'],usb_boot_policy={**lease,'pending':False,
        'observed_after_return':observed,'restoration_acknowledged':True})

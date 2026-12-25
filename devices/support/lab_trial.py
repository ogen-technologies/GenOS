"""Explicit native session dispatch. Inspection can never reach this module.

The trusted board workflow owns resource checks, exclusive USB access, durable
rollback and full original-partition readback. Unknown boards have no fallback.
"""
import argparse
import os
from pathlib import Path
import sys

from .catalog import identifier
from .lab import host_tools
from .lab_adapters import ADAPTERS
from .lab_checks import arguments as check_arguments, run as check, require_checks


def return_timeout(value):
    seconds=int(value)
    if not 60<=seconds<=1800:
        raise argparse.ArgumentTypeError('USB return timeout must be between 60 and 1800 seconds')
    return seconds


def arguments(parser):
    check_arguments(parser)
    parser.add_argument("--serial", required=True, help="explicit selected USB device; never a marketing model")
    parser.add_argument("--checks",type=Path,help="reuse an exact passed report after rehashing all inputs and checker sources")
    parser.add_argument('--return-timeout',type=return_timeout,default=600,
                        help='seconds allowed for the normal system and manual USB reconnection (60..1800)')


def run(args):
    identifier(args.device)
    adapter = ADAPTERS.get(args.device)
    if adapter is None:
        raise ValueError("Native board adapter not implemented; no automatic reboot or write")
    timeout=return_timeout(getattr(args,'return_timeout',600))
    if getattr(args,'checks',None):
        require_checks(args.checks,args)
    elif not check(args):
        raise ValueError("Offline acceptance failed; no USB operation performed")
    host_tools()
    # Replace this process so cancellation and mandatory restoration remain
    # owned by the original board workflow, without a second USB lock owner.
    timeout_options=[adapter.return_timeout_option,str(timeout)] if adapter.return_timeout_option else []
    command = [sys.executable, str(adapter.native_entry), *adapter.native_options, *timeout_options,
               "--image", str(Path(args.image).resolve()), "--snapshot", str(Path(args.snapshot).resolve()),
               "--serial", args.serial]
    os.execv(sys.executable, command)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Device Lab — explicit grouped native test and verified restoration")
    arguments(parser)
    args = parser.parse_args(argv)
    try:
        run(args)
        return 0
    except (ValueError, OSError, RuntimeError) as error:
        parser.exit(2, str(error).replace(args.serial, "[selected-device]") + "\n")

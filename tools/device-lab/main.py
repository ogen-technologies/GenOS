#!/usr/bin/env python3
"""Standalone host companion; shares the device pipeline, no duplicate backend."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from device_support import lab, lab_checks, lab_trial, lab_results,lab_calibration,lab_workbench,lab_probe
from device_support.discovery import transports
from device_support import lab_install, lab_graphics, lab_owned_probe, lab_safety, lab_maintenance
from device_support import lab_qualification, lab_reference
from device_support import lab_campaign, lab_images, lab_workflow, lab_releases
from device_support import lab_connection


def main():
    argv = sys.argv[1:]
    # Keep the short entry point used by make and earlier captures compatible.
    if not argv or (argv[0].startswith("--") and argv[0] != "--help"):
        argv.insert(0, "inspect")
    parser = argparse.ArgumentParser(description="OGEN Device Lab — inventaire complet et portage")
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("list", help="list USB devices and available read transports")
    commands.add_parser("pc-status", help="native PC implementation, virtual proofs and physical blockers; no hardware access")
    from device_support import pc_bundle
    pc_bundle.arguments(commands.add_parser('pc-bundle', help='versioned self-contained PC preview/export; no physical installation'))
    lab_connection.arguments(commands.add_parser('connection',help='read-only USB visibility; no ADB server, reset or permission change'))
    lab.arguments(commands.add_parser("inspect", help="complete read-only survey and offline dashboard"))
    lab_checks.arguments(commands.add_parser("verify", help="grouped checks without hardware access"))
    lab_trial.arguments(commands.add_parser("trial", help="explicit native trial with verified restoration"))
    lab_results.arguments(commands.add_parser("results", help="replay captured native measurements and diagnose dependencies"))
    lab_calibration.arguments(commands.add_parser('calibrate',help='guided native calibration with independent validation and rollback'))
    lab_probe.arguments(commands.add_parser('probe',help='registered native measurement with bounded scope and checked rollback'))
    lab_probe.replay_arguments(commands.add_parser('probe-results',help='finalize a captured probe without any USB operation'))
    lab_workbench.arguments(commands.add_parser('serve',help='local interactive calibration workbench'))
    lab_install.arguments(commands.add_parser('install',help='qualified native enrollment, permanent boot and journal-bound resume'))
    lab_graphics.arguments(commands.add_parser("graphics", help="offline GPU/display identity and qualification plan"))
    lab_owned_probe.arguments(commands.add_parser('owned-probe', help='bounded diagnostic restoring the installed OGEN; no legacy rollback'))
    lab_safety.arguments(commands.add_parser('safety', help='read-only safety gates and missing qualifications; never grants access from flags'))
    lab_qualification.arguments(commands.add_parser('qualify-local', help='revalidate local candidate, return and collected observations; no USB'))
    lab_maintenance.arguments(commands.add_parser('maintenance', help='explicit registered recovery maintenance; never flash or erase'))
    lab_reference.arguments(commands.add_parser('reference-probe', help='bounded read-only collector in a retained reference environment'))
    lab_campaign.arguments(commands.add_parser('campaign', help='per-unit inventory, preparation and explicit resumable diagnostics'))
    lab_images.arguments(commands.add_parser('images', help='deduplicated, scoped image library; no deployment'))
    lab_workflow.arguments(commands.add_parser('workflow', help='durable bounded task graph; explicit device execution'))
    from device_support import lab_jobs
    lab_jobs.arguments(commands.add_parser('jobs',help='inspect or reconcile a lost workbench acknowledgement; never replay'))
    lab_releases.arguments(commands.add_parser('releases',help='immutable signed target releases, separate from unit admission'))
    linux = commands.add_parser('collect-linux', help='read-only local Linux survey for offline import; no USB')
    linux.add_argument('--output', type=Path, required=True)
    from device_support.discovery import pc
    pc.arguments(commands.add_parser('discover-pc', help='read-only local PC inventory, offline dashboard and port plan'))
    args = parser.parse_args(argv)
    try:
        if args.action=='pc-status':
            from device_support.pc_qualification import status
            print(json.dumps(status(),indent=2))
        elif args.action=='pc-bundle':
            return pc_bundle.run(args)
        elif args.action == 'connection':
            lab_connection.run(args)
        elif args.action == "inspect":
            lab.run(args)
        elif args.action == "verify":
            return 0 if lab_checks.run(args) else 2
        elif args.action == "trial":
            lab_trial.run(args)
        elif args.action == "results":
            lab_results.run(args)
        elif args.action=='calibrate':
            lab_calibration.run(args)
        elif args.action=='probe':
            lab_probe.run(args)
        elif args.action=='probe-results':
            return 0 if lab_probe.replay(args) else 2
        elif args.action=='serve':
            lab_workbench.run(args)
        elif args.action=="graphics":
            lab_graphics.run(args)
        elif args.action=='install':
            lab_install.run(args)
        elif args.action=='owned-probe':
            lab_owned_probe.run(args)
        elif args.action=='safety':
            return 0 if lab_safety.run(args) else 2
        elif args.action=='qualify-local':
            lab_qualification.run(args)
        elif args.action=='maintenance':
            lab_maintenance.run(args)
        elif args.action=='reference-probe':
            lab_reference.run(args)
        elif args.action=='campaign':
            lab_campaign.run(args)
        elif args.action=='images':
            lab_images.run(args)
        elif args.action=='workflow':
            lab_workflow.cli(args)
        elif args.action=='jobs':
            lab_jobs.cli(args)
        elif args.action=='releases':
            lab_releases.run(args)
        elif args.action=='collect-linux':
            from device_support.discovery import linux, bundle
            print(bundle.create('linux-local',linux.capture(),args.output))
        elif args.action=='discover-pc':
            print(pc.collect_report(args.output, survey=args.bundle))
        else:
            lab.host_tools()
            print(json.dumps(transports.inventory(), indent=2))
        return 0
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        message = str(error)
        selected = getattr(args, "serial", None)
        for serial in (selected if isinstance(selected, list) else [selected]):
            if serial:
                message = message.replace(serial, "[selected-device]")
        parser.exit(2, message + "\n")


if __name__ == "__main__":
    raise SystemExit(main())

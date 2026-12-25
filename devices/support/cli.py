#!/usr/bin/env python3
"""Catalogue, compile, package and deploy Gen OS through a selected BSP."""
import argparse
import json
import os
from pathlib import Path
import subprocess
from device_support.catalog import ROOT, catalogue, load
from device_support.recipe import resolve_recipe
from device_support.build import build
from device_support.artifacts import package, staged_package, verify_image, verify_package


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    from .discovery.cli import register as discovery_commands
    discovery_commands(commands)
    from .lab import arguments as lab_arguments
    lab_arguments(commands.add_parser("lab", help="one read-only device capture, analysis and local port dashboard"))
    from .lab_checks import arguments as lab_check_arguments
    lab_check_arguments(commands.add_parser("lab-verify",help="run the board's registered offline checks together"))
    from .lab_trial import arguments as lab_trial_arguments
    lab_trial_arguments(commands.add_parser("lab-trial", help="explicit grouped native test with verified rollback"))
    from .lab_results import arguments as lab_results_arguments
    lab_results_arguments(commands.add_parser("lab-results",help="normalize captured native findings offline"))
    from .lab_calibration import arguments as lab_calibration_arguments
    lab_calibration_arguments(commands.add_parser('lab-calibrate',help='guided calibration with independent validation'))
    from .lab_workbench import arguments as lab_workbench_arguments
    lab_workbench_arguments(commands.add_parser('lab-ui',help='local interactive Device Lab workbench'))
    commands.add_parser("list", help="supported targets and research profiles")
    commands.add_parser("pc-status", help="read-only native PC implementation and proof status; never grants installation")
    from . import pc_bundle
    pc_bundle.arguments(commands.add_parser('pc-bundle', help='self-contained virtual PC export, verification and launch; no physical installer'))
    probe = commands.add_parser("probe-run", help="temporary native diagnostic; no partition write")
    probe.add_argument("--device", required=True)
    probe.add_argument("--serial", required=True)
    probe.add_argument("--image", required=True)
    probe_package = commands.add_parser("probe-package", help="package a native diagnostic using verified firmware metadata")
    probe_package.add_argument("--device", required=True)
    probe_package.add_argument("--raw", required=True)
    probe_package.add_argument("--stock-boot", required=True)
    probe_package.add_argument("--stock-recovery", help="retain the exact firmware overlay for a recovery trial")
    probe_package.add_argument("--output", required=True)
    probe_package.add_argument("--mode", choices=("visual", "trace"), default="visual")
    for action, description in (("probe-trial", "write recovery for a native diagnostic, then restore and verify its original"),
                                ("probe-restore", "restore only the exact saved recovery partition")):
        command = commands.add_parser(action, help=description)
        command.add_argument("--device", required=True)
        command.add_argument("--serial", required=True)
        command.add_argument("--snapshot", required=True)
        if action == "probe-trial":
            command.add_argument("--image", required=True)
        else:
            command.add_argument("--journal", help="resolve this interrupted trial after verified restoration")
            command.add_argument("--wait-seconds", type=int, default=150, help="wait 1..1800 seconds for the selected USB device")
    boot_image = commands.add_parser("inspect-boot", help="inspect a local boot container; never deploy it")
    boot_image.add_argument("image")
    for action in ("inspect", "snapshot-boot"):
        command = commands.add_parser(action, help="read-only selected USB preparation; no flash or reboot")
        command.add_argument("--device", required=True)
        command.add_argument("--serial", help="select one authorized USB device; never saved")
        if action == "inspect":
            command.add_argument("--output", help="JSON report, with a text sibling")
    formatter = commands.add_parser("fmt", help="format Rust BSP sources outside the Cargo module tree")
    formatter.add_argument("--check", action="store_true")
    for action in ("info", "plan", "build", "package", "deploy"):
        command = commands.add_parser(action)
        command.add_argument("--device", default="qemu-virt")
        if action == "info":
            continue
        command.add_argument("--variant")
        command.add_argument("--screen")
        command.add_argument("--layout", choices=("adaptive", "classic", "desktop"), default="adaptive")
        command.add_argument("--features", nargs="*", default=[])
        if action == "build":
            command.add_argument("--lint", action="store_true")
        if action in ("package", "deploy"):
            command.add_argument("--no-build", action="store_true", help="use an existing verified artifact")
        if action == "deploy":
            pc_bundle.trust_arguments(command)
            command.add_argument("--package", help="boot a verified versioned package instead of the build cache")
            command.add_argument("--dry-run", action="store_true", help="show the recipe without building or launching")
            command.add_argument("--headless", action="store_true")
            command.add_argument("--temporary", action="store_true", help="boot without the persistent development disk")
            command.add_argument("--graphics", choices=("auto", "ramfb", "virgl"), default=os.environ.get("GRAPHICS", "auto"))
            command.add_argument("--render-node")
    args = parser.parse_args()
    if getattr(args, "temporary", False):
        os.environ["GEN_OS_TEMPORARY"] = "1"
    try:
        if args.action=='pc-status':
            from .pc_qualification import status
            print(json.dumps(status(),indent=2))
            return 0
        if args.action=='pc-bundle':
            return pc_bundle.run(args)
        if args.action=='lab-ui':
            from .lab_workbench import run as workbench_run
            workbench_run(args)
            return 0
        if args.action=='lab-calibrate':
            from .lab_calibration import run as calibrate_run
            calibrate_run(args)
            return 0
        if args.action == "lab-results":
            from .lab_results import run as lab_results_run
            lab_results_run(args)
            return 0
        if args.action == "lab-trial":
            from .lab_trial import run as lab_trial_run
            lab_trial_run(args)
            return 0
        if args.action == "lab-verify":
            from .lab_checks import run as lab_checks_run
            return 0 if lab_checks_run(args) else 2
        if args.action == "lab":
            from .lab import run as lab_run
            lab_run(args)
            return 0
        if args.action in ("discover", "discover-pc", "analyze-device", "port-plan", "prepare-device", "check-device-image"):
            from .discovery.cli import run as discovery_run
            return discovery_run(args)
        if args.action == "inspect-boot":
            from .boot_image import inspect_image
            print(json.dumps(inspect_image(args.image), indent=2, ensure_ascii=False))
            return 0
        if args.action == "list":
            for device in catalogue():
                print(f"{device.id:22} {device.status:10} {device.name}")
            return 0
        if args.action == "fmt":
            sources = sorted({path for d in catalogue() if d.kernel
                              for path in (d.kernel.source, *d.kernel.extra_sources) if path.suffix == ".rs"})
            return subprocess.call(["rustfmt", "--edition", "2024", "--config", "skip_children=true"]
                                   + (["--check"] if args.check else []) + [str(p) for p in sources], cwd=ROOT)
        device = load(args.device)
        if args.action == "probe-package":
            from .probe_image import package_probe
            print(json.dumps(package_probe(device, args.raw, args.stock_boot, args.output,
                                           stock_recovery=args.stock_recovery, mode=args.mode), indent=2))
            return 0
        if args.action == "probe-trial":
            from .recovery_trial import run_recovery_trial
            print(run_recovery_trial(device, args.image, args.snapshot, args.serial))
            return 0
        if args.action == "probe-restore":
            from .recovery_trial import restore_recovery
            print(restore_recovery(device, args.snapshot, args.serial, trial=args.journal,
                                   arrival_seconds=args.wait_seconds))
            return 0
        if args.action == "probe-run":
            from .bringup import run_probe
            run_probe(device, args.image, args.serial)
            return 0
        if args.action == "info":
            print(json.dumps({"id": device.id, "name": device.name, "status": device.status,
                              "variants": [v.name for v in device.variants],
                              "deployment": device.deployment.adapter,
                              "evidence": str(device.evidence.relative_to(ROOT)) if device.evidence else None,
                              "inspection": device.inspection.adapter if device.inspection else None,
                              "blockers": device.blockers}, indent=2, ensure_ascii=False))
            return 0
        if args.action == "inspect":
            from .inspection import inspect, save_report
            from .evidence import render_report
            report = inspect(device, args.serial)
            output = args.output or str(ROOT / "artifacts" / "devices" / device.id / "inspection.json")
            save_report(report, output)
            print(render_report(report), end="")
            print(f"Rapport : {output}")
            if not report["deployment"]["ready"]:
                print("Portage natif non démarrable : " + " ".join(device.blockers))
            return 0
        if args.action == "snapshot-boot":
            from .inspection import snapshot
            print(snapshot(device, args.serial))
            return 0
        recipe = resolve_recipe(device, args.variant, args.screen, args.layout, args.features)
        if args.action == 'deploy' and args.package:
            if recipe.device.architecture == 'x86_64':
                if args.dry_run:
                    report = pc_bundle.inspect(args.package, recipe, **pc_bundle.trust_options(args))
                    from .recipe import deployment_version
                    recipe = deployment_version(recipe, report['manifest']['os_version'])
            else:
                from .artifacts import package_recipe
                recipe = package_recipe(args.package, recipe)
        if args.action == "plan" or (args.action == "deploy" and args.dry_run):
            details = recipe.describe()
            if args.action == "deploy" and args.package:
                if recipe.device.architecture != 'x86_64':
                    verify_package(args.package, recipe)
                details["package"] = str(Path(args.package).resolve())
                details["image_source"] = "verified-package"
                del details["image"]
            print(json.dumps(details, indent=2, ensure_ascii=False))
            return 0
        if args.action == "build":
            print(build(recipe, args.lint))
            return 0
        if args.action in ("package", "deploy"):
            if recipe.features:
                raise ValueError("les images de test/fautes ne sont pas des versions déployables")
            if args.action == "deploy" and args.package:
                if recipe.device.architecture == 'x86_64':
                    if args.graphics not in ('auto', 'ramfb') or args.render_node:
                        raise ValueError('PC deployment bundle supports CPU GOP only')
                    return pc_bundle.launch(args.package, recipe, headless=args.headless,
                                            **pc_bundle.trust_options(args))
                from .deployment_adapters import launch
                with staged_package(args.package, recipe) as image:
                    return launch(recipe, kernel=image, graphics=args.graphics,
                                  render_node=args.render_node, headless=args.headless)
            if not args.no_build:
                build(recipe)
            verify_image(recipe.image, recipe)
            if args.action == "package":
                if recipe.device.architecture == 'x86_64':
                    print(pc_bundle.export(recipe))
                    return 0
                print(package(recipe))
                return 0
            from .deployment_adapters import launch
            return launch(recipe, graphics=args.graphics, render_node=args.render_node, headless=args.headless)
    except (ValueError, RuntimeError, OSError) as error:
        parser.error(str(error))
    except subprocess.CalledProcessError as error:
        return error.returncode
    except subprocess.TimeoutExpired:
        parser.error("Délai de communication dépassé ; aucune installation déclarée réussie")


if __name__ == "__main__":
    raise SystemExit(main())

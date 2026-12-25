"""CLI composition; discovery cannot reach a reboot or deployment adapter."""
import hashlib
import json
from pathlib import Path

from ..boot_image import inspect_image
from . import analysis, bundle, planning, preflight, transports


def register(commands):
    from . import pc
    pc.arguments(commands.add_parser('discover-pc', help='read-only local PC survey and port plan; no install'))
    discover = commands.add_parser("discover", help="read-only discovery without a pre-existing device profile")
    discover.add_argument("--list", action="store_true", help="list USB selectors; identifiers are not persisted")
    discover.add_argument("--transport", choices=("adb-usb", "fastboot-usb"), default="adb-usb")
    discover.add_argument("--serial", help="explicit physical USB selector")
    discover.add_argument("--output", help="new private survey directory; never overwrite an existing capture")
    analyze = commands.add_parser("analyze-device", help="replay a verified survey offline; no USB access")
    analyze.add_argument("--bundle", required=True)
    analyze.add_argument("--boot-image", help="inspect a local original boot container without executing it")
    analyze.add_argument("--firmware-image", help="match exact local firmware bytes to recorded behaviors")
    analyze.add_argument("--output", help="new normalized JSON analysis; raw captures remain private")
    plan = commands.add_parser("port-plan", help="offline port work plan; never an installation permission")
    plan.add_argument("--bundle", required=True)
    plan.add_argument("--device", help="reuse a matching research profile's dependency graph")
    prepare = commands.add_parser("prepare-device", help="create non-executable research scaffolding for a new device")
    prepare.add_argument("--bundle", required=True)
    prepare.add_argument("--id", required=True)
    check = commands.add_parser("check-device-image", help="offline candidate image checks against observed firmware constraints")
    check.add_argument("--bundle", required=True)
    check.add_argument("--image", required=True)


def run(args):
    if args.action == 'discover-pc':
        from . import pc
        print(pc.collect_report(args.output, survey=args.bundle))
        return 0
    if args.action == "discover":
        if args.list:
            print(json.dumps(transports.inventory(), indent=2))
            return 0
        records = transports.capture(args.transport, args.serial)
        directory = bundle.create(args.transport, records, args.output)
        print(directory)
        return 0
    if args.action == "analyze-device":
        report = analysis.analyze(args.bundle)
        if args.boot_image:
            report["boot_container"] = inspect_image(args.boot_image)
            with Path(args.boot_image).open("rb") as stream:
                report["boot_container"]["sha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
        if args.firmware_image:
            checksum = bundle.sha256(bundle.read(args.firmware_image, bundle.MAX_BLOB))
            report["local_firmware_sha256"] = checksum
            report["matched_local_firmware_rules"] = analysis.knowledge({checksum})
        if args.output:
            path = Path(args.output)
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("x") as stream:
                json.dump(report, stream, indent=2)
                stream.write("\n")
        print(json.dumps(report, indent=2))
        return 0
    if args.action == "port-plan":
        print(json.dumps(planning.plan(args.bundle, args.device), indent=2, ensure_ascii=False))
        return 0
    if args.action == "prepare-device":
        print(planning.scaffold(args.bundle, args.id))
        return 0
    if args.action == "check-device-image":
        result = preflight.check(args.bundle, args.image)
        print(json.dumps(result, indent=2))
        return 0 if result["known_checks_passed"] else 2
    raise ValueError("Unknown discovery action")

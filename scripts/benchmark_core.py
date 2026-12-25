#!/usr/bin/env python3
"""Compare two verified kernels, alternating their order on the same QEMU/GPU.

Ten seconds of continuous swipes per sample, or two-second windows that check
high quality before adaptive degradation can start. No screenshots during or
after timing. Reports submissions, not physical presentation; no performance
gate depends on host scheduling. Reuses the normal build cache and bounded logs.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
from statistics import median
import tempfile
import time

from build_kernel import build
from device_support.catalog import identifier
from display_profiles import resolve, verify_image
from graphics_backend import cache_environment, guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest
from smoke_graphics import statistics


METRICS = (
    "submitted_per_second", "prepare_mean_us", "encode_mean_us", "transfer_mean_us",
    "submit_mean_us", "queue_p95_us", "wake_late_mean_us", "irq_late_mean_us", "missed",
)


def open_temporary_session(guest):
    """Complete bootstrap before unlocking; never measure the public cover."""
    guest.wait('BOOT_READY', timeout=30)
    if b'SYSTEM_STATE: Temporary' not in guest.output:
        guest.wait('SYSTEM_STATE: Temporary', timeout=30)
    guest.send('unlock', 'OK')
    assert b'locked=false' in guest.status(), 'Temporary benchmark session is locked'
    time.sleep(3)  # Let the unlock notice expire outside the measured workload.
    guest.send('ui home', 'UI: Home / None / search=false')


def measure(kernel, label, gic, backend, node, window_seconds=10):
    guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
    try:
        open_temporary_session(guest)
        guest.send("ui apps", "UI: Applications / None / search=false")
        time.sleep(.4)
        guest.send("ui home", "UI: Home / None / search=false")
        time.sleep(.4)
        if window_seconds == 2:
            initial = statistics(guest)
            assert initial["quality"] == "High" and initial["target_hz"] == 120, initial
        guest.send("ui stats-reset", "GRAPHICS_STATS_RESET")
        guest.send("ui bench", "GRAPHICS_BENCH_STARTED")
        if window_seconds == 10:
            guest.wait("GRAPHICS_BENCH_DONE", timeout=15)
        else:
            # Stop measuring before the three one-second overload windows
            # required to lower quality. The disposable guest is then closed.
            # Check both ends; an overloaded host must fail, not silently
            # compare different blur levels. No kernel policy is overridden.
            time.sleep(window_seconds)
        result = statistics(guest)
        if window_seconds == 2:
            assert result["quality"] == "High" and result["target_hz"] == 120, result
            assert result["elapsed_us"] < 2_800_000, result
        assert result["backend"] == backend and result["submitted"] > 0
        assert result["completed"] >= result["submitted"] - 2
        assert not guest_failed(guest.output), guest.output[-2000:]
        if "transport_notifications" in result:
            assert result["transport_notifications"] == result["submitted"]
            assert result["transport_requests"] >= 3 * result["submitted"]
        return result
    finally:
        guest.close()


def snapshot(kernel, directory, display, gic):
    """Pin verified bytes, including when baseline is the next build's output."""
    directory.mkdir()
    image = directory / "gen-kernel"
    shutil.copyfile(kernel, image)
    shutil.copyfile(Path(kernel).with_suffix(".json"), image.with_suffix(".json"))
    # Recheck the copy: concurrent replacement of either original is rejected.
    verify_image(image, display, gic)
    return image


def compare(args, baseline, directory, display):
    backend, node, _ = resolve_graphics("virgl", args.render_node)
    os.environ.update({k: v for k, v in cache_environment().items() if k.startswith("MESA_")})
    candidate = snapshot(build(args.gic, screen=args.screen), directory / "candidate", display, args.gic)
    kernels = {"baseline": baseline, "candidate": candidate}
    results = {key: [] for key in kernels}
    identities = {key: hashlib.sha256(Path(path).read_bytes()).hexdigest() for key, path in kernels.items()}
    for sample in range(args.samples):
        order = ("baseline", "candidate") if sample % 2 == 0 else ("candidate", "baseline")
        for key in order:
            prefix = f"core-{args.label}" if args.label else "core"
            result = measure(kernels[key], f"{prefix}-{key}-{sample}", args.gic,
                             backend, node, args.window_seconds)
            results[key].append(result)
            print(f'{key} {sample + 1}/{args.samples}: {result["submitted_per_second"]} submissions/s, '
                  f'queue={result["submit_mean_us"]} us, quality={result["quality"]}', flush=True)
    medians = {
        key: {metric: median(sample[metric] for sample in samples)
              for metric in METRICS if all(metric in sample for sample in samples)}
        for key, samples in results.items()
    }
    report = {"screen": display.size, "gic": args.gic, "backend": backend, "render_node": node,
              "window_seconds": args.window_seconds,
              "quality_policy": "verified-high" if args.window_seconds == 2 else "adaptive",
              "kernel_sha256": identities, "presented": "unknown", "samples": results, "median": medians}
    label = f"core-{args.label}" if args.label else "core-performance"
    destination = ARTIFACTS / f"{label}-{display.width}x{display.height}-gic{args.gic}.json"
    destination.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(medians, indent=2), flush=True)
    print(destination, flush=True)


def run(args):
    display = resolve(args.screen)
    # Preserve the old build before compiling; both verified snapshots are
    # immutable for the comparison, then deleted, without another build cache.
    with tempfile.TemporaryDirectory(prefix="ogen-core-benchmark-") as temporary:
        directory = Path(temporary)
        baseline = snapshot(args.baseline, directory / "baseline", display, args.gic)
        compare(args, baseline, directory, display)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True, help="verified old kernel, with its .json manifest")
    parser.add_argument("--screen", default="phone-qhd")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--samples", type=int, choices=range(1, 6), default=3)
    parser.add_argument("--render-node")
    parser.add_argument("--label", type=identifier, help="distinct name for this comparison report")
    parser.add_argument("--window-seconds", type=int, choices=(2, 10), default=10,
                        help="2 checks high quality on short windows; 10 exercises adaptive quality")
    options = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: benchmarks use disposable sessions")
    ARTIFACTS.mkdir(exist_ok=True)
    run(options)

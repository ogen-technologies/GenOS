#!/usr/bin/env python3
"""Compare retained render_cost reports without masking visual/work regressions.

Timings are medians of repeated runs on the same host, not tablet FPS. Pixel
changes and extra damaged pixels fail unconditionally. Timing regressions are
reported for review; --fail-on-regression is for controlled benchmark hosts.
Historical schema 1 and continuity-v1 schema 2 are separate workloads.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
from statistics import median

REQUIRED = {(mode, scene) for mode in ("Maximum", "Balanced", "Low")
            for scene in ("library", "keyboard", "recents", "window")}
CONTINUITY_REQUIRED = {(mode, scene) for mode in ("Maximum", "Balanced", "Low")
                       for scene in ("controls-morph-v1", "launcher-rail-v1",
                                     "communication-direct-v1", "folder-search-v1")}
HEADER = ("schema", "kind", "hardware_measured", "forced_scene_invalidations",
          "frames_per_sample", "repetitions", "trace_contract", "logical_width",
          "logical_height", "scene_invalidation_owner")


def samples(report):
    if (type(report.get("schema")) is not int or report["schema"] not in (1, 2)
            or report.get("kind") != "host-cpu-render-cost"
            or report.get("hardware_measured") is not False
            or report.get("forced_scene_invalidations") is not False):
        raise ValueError("use retained host CPU reports (--retained --verify-pixels)")
    required = REQUIRED
    if report["schema"] == 2:
        if report.get("trace_contract") != "continuity-v1":
            raise ValueError("unsupported schema 2 trace contract")
        for field in ("logical_width", "logical_height"):
            if type(report.get(field)) is not int or report[field] <= 0:
                raise ValueError("invalid logical dimensions: " + field)
        owner = report.get("scene_invalidation_owner")
        if not isinstance(owner, str) or not owner.strip():
            raise ValueError("missing scene invalidation owner")
        required = CONTINUITY_REQUIRED
    for field in ("frames_per_sample", "repetitions"):
        if type(report.get(field)) is not int or report[field] <= 0:
            raise ValueError("invalid sample count: " + field)
    result = {}
    for row in report.get("samples", []):
        key = (row.get("mode"), row.get("scenario"))
        if key in result or not all(isinstance(v, str) for v in key):
            raise ValueError("duplicate or invalid scene identity")
        for field in ("mean_ns", "p50_ns", "p95_ns"):
            if type(row.get(field)) is not int or row[field] <= 0:
                raise ValueError("invalid timing: " + field)
        for field in ("pixel_checksum", "logical_damage_pixels", "regional_frames"):
            if type(row.get(field)) is not int or row[field] < 0:
                raise ValueError("missing verified pixels/work counters: " + field)
        result[key] = row
    if not required <= result.keys():
        raise ValueError("all three graphics modes and four standard scenes are required")
    return result


def compare(baselines, candidates, threshold=5.0):
    if not baselines or not candidates or not math.isfinite(threshold) or threshold < 0:
        raise ValueError("nonempty reports and a finite nonnegative threshold required")
    reports = [*baselines, *candidates]
    tables = [samples(r) for r in reports]
    for report, table in zip(reports, tables):
        if any(report.get(k) != reports[0].get(k) for k in HEADER) or table.keys() != tables[0].keys():
            raise ValueError("incompatible workloads; do not compare different build/scenario settings")
    errors, rows = [], []
    for key in sorted(tables[0]):
        values = [table[key] for table in tables]
        if any(v["pixel_checksum"] != values[0]["pixel_checksum"] for v in values):
            errors.append(f"{key}: whole-frame pixels differ (or reference is nondeterministic)")
        before, after = values[:len(baselines)], values[len(baselines):]
        if max(v["logical_damage_pixels"] for v in after) > min(v["logical_damage_pixels"] for v in before):
            errors.append(f"{key}: damaged pixel workload increased")
        metrics = {}
        for metric in ("mean_ns", "p95_ns"):
            a, b = median(v[metric] for v in before), median(v[metric] for v in after)
            metrics[metric] = {"baseline": a, "candidate": b, "change_percent": round(100 * (b / a - 1), 2)}
        rows.append({"mode": key[0], "scenario": key[1], "metrics": metrics,
                     "timing_review_required": any(m["candidate"] > m["baseline"] * (1 + threshold / 100)
                                                   for m in metrics.values())})
    result = {"schema": 1, "kind": "cpu-render-contract-comparison", "contract_passed": not errors,
            "errors": errors, "threshold_percent": threshold,
            "timing_review_required": any(r["timing_review_required"] for r in rows),
            "baseline_runs": len(baselines), "candidate_runs": len(candidates), "scenes": rows,
            "limits": ["CPU host rendering only; excludes scaling/scanout; not tablet FPS.",
                       "Use the same host, affinity, build options and workload; alternate reference/candidate runs.",
                       "Timings vary with host scheduling; repeat and inspect mean and p95 before attributing a regression.",
                       "Exact pixels are required for algorithmic optimization, not intentional visual redesigns."]}
    if reports[0]["schema"] == 2:
        result.update(input_schema=2, **{field: reports[0][field] for field in (
            "trace_contract", "logical_width", "logical_height", "scene_invalidation_owner")})
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, nargs="+", required=True)
    parser.add_argument("--candidate", type=Path, nargs="+", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--threshold-percent", type=float, default=5.0)
    parser.add_argument("--fail-on-regression", action="store_true")
    args = parser.parse_args()
    paths = [*args.baseline, *args.candidate]
    if args.output.resolve() in {p.resolve() for p in paths}:
        parser.error("output must not overwrite an input")
    try:
        raw = [p.read_bytes() for p in paths]
        docs = [json.loads(data) for data in raw]
        report = compare(docs[:len(args.baseline)], docs[len(args.baseline):], args.threshold_percent)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(str(error))
    report["inputs"] = [{"path": str(p), "sha256": hashlib.sha256(data).hexdigest()} for p, data in zip(paths, raw)]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(f"contracts={'PASS' if report['contract_passed'] else 'FAIL'} "
          f"timing_review={report['timing_review_required']} report={args.output}")
    if not report["contract_passed"] or (args.fail_on_regression and report["timing_review_required"]):
        raise SystemExit(1)


if __name__ == "__main__":
    main()

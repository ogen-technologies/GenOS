from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from compare_cpu_reports import REQUIRED, compare


def report():
    return {"schema": 1, "kind": "host-cpu-render-cost", "hardware_measured": False,
            "forced_scene_invalidations": False, "frames_per_sample": 240, "repetitions": 5,
            "samples": [{"mode": mode, "scenario": scene, "mean_ns": 100, "p50_ns": 90,
                         "p95_ns": 150, "pixel_checksum": 123, "logical_damage_pixels": 1000,
                         "regional_frames": 20} for mode, scene in sorted(REQUIRED)]}


def continuity_report():
    result = report()
    result.update(schema=2, trace_contract="continuity-v1", logical_width=480,
                  logical_height=800, scene_invalidation_owner="Renderer::invalidate_scene_cache")
    result["samples"] = [dict(result["samples"][0], mode=mode, scenario=scene)
                         for mode in ("Maximum", "Balanced", "Low")
                         for scene in ("controls-morph-v1", "launcher-rail-v1",
                                       "communication-direct-v1", "folder-search-v1")]
    return result


class PerformanceReportTests(unittest.TestCase):
    def test_equal_images_and_less_work_pass(self):
        before, after = report(), report()
        after["samples"][0].update(mean_ns=50, logical_damage_pixels=500)
        result = compare([before, before], [after, after])
        self.assertTrue(result["contract_passed"])
        self.assertFalse(result["timing_review_required"])
        self.assertEqual(result["scenes"][0]["metrics"]["mean_ns"]["change_percent"], -50)

    def test_continuity_reports_match_exact_contract_and_scene_names(self):
        before, after = continuity_report(), continuity_report()
        after["samples"][0].update(mean_ns=50, logical_damage_pixels=500)
        result = compare([before, before], [after, after])
        self.assertTrue(result["contract_passed"])
        self.assertFalse(result["timing_review_required"])
        self.assertEqual(result["input_schema"], 2)
        for field in ("trace_contract", "logical_width", "logical_height", "scene_invalidation_owner"):
            self.assertEqual(result[field], before[field])
        self.assertEqual({(row["mode"], row["scenario"]) for row in result["scenes"]},
                         {(row["mode"], row["scenario"]) for row in before["samples"]})
        self.assertEqual(len(result["scenes"]), 12)

    def test_continuity_dimensions_contract_and_options_must_match(self):
        for field, value in (("logical_width", 481), ("logical_height", 1200),
                             ("trace_contract", "continuity-v2"),
                             ("scene_invalidation_owner", "UiState::invalidate"),
                             ("frames_per_sample", 120), ("repetitions", 3),
                             ("forced_scene_invalidations", True)):
            changed = continuity_report()
            changed[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                compare([continuity_report()], [changed])

    def test_continuity_requires_valid_metadata_and_all_new_scenes(self):
        cases = []
        for field in ("trace_contract", "logical_width", "logical_height", "scene_invalidation_owner"):
            missing = continuity_report(); del missing[field]; cases.append(missing)
        for field, value in (("logical_width", 0), ("logical_height", -1),
                             ("logical_width", True), ("logical_height", "800"),
                             ("scene_invalidation_owner", "")):
            invalid = continuity_report(); invalid[field] = value; cases.append(invalid)
        partial = continuity_report(); partial["samples"].pop(); cases.append(partial)
        renamed = continuity_report(); renamed["samples"] = report()["samples"]; cases.append(renamed)
        for invalid in cases:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                compare([invalid], [invalid])

    def test_historical_and_continuity_workloads_cannot_be_mixed(self):
        for before, after in ((report(), continuity_report()), (continuity_report(), report())):
            with self.subTest(schema=before["schema"]), self.assertRaises(ValueError):
                compare([before], [after])

    def test_faster_but_wrong_pixels_or_more_damage_fail(self):
        for factory in (report, continuity_report):
            for change in ({"pixel_checksum": 456}, {"logical_damage_pixels": 1001}):
                after = factory()
                after["samples"][0].update(mean_ns=50, **change)
                with self.subTest(schema=after["schema"], change=change):
                    self.assertFalse(compare([factory()], [after])["contract_passed"])

    def test_tail_latency_regression_is_visible_without_a_flaky_default_gate(self):
        after = report()
        after["samples"][0].update(mean_ns=90, p95_ns=180)
        result = compare([report()], [after])
        self.assertTrue(result["contract_passed"])
        self.assertTrue(result["timing_review_required"])

    def test_partial_duplicate_unverified_and_incompatible_inputs_are_rejected(self):
        cases = []
        r = report(); r["samples"].pop(); cases.append(r)
        r = report(); r["samples"].append(deepcopy(r["samples"][0])); cases.append(r)
        r = report(); r["samples"][0]["pixel_checksum"] = None; cases.append(r)
        r = report(); r["frames_per_sample"] = 12; cases.append(r)
        r = report(); r["forced_scene_invalidations"] = True; cases.append(r)
        r = report(); r["samples"][0]["mean_ns"] = 0; cases.append(r)
        for invalid in cases:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                compare([report()], [invalid])

    def test_unstable_reference_and_missing_runs_are_rejected(self):
        different = report()
        different["samples"][0]["pixel_checksum"] = 999
        self.assertFalse(compare([report(), different], [report()])["contract_passed"])
        for before, after, threshold in [([], [report()], 5), ([report()], [], 5),
                                         ([report()], [report()], float("nan")),
                                         ([report()], [report()], -1)]:
            with self.assertRaises(ValueError):
                compare(before, after, threshold)

    def test_cli_fails_on_visual_regression_and_only_gates_timings_when_requested(self):
        script = Path(__file__).with_name("compare_cpu_reports.py")
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            before, after, output = (folder / name for name in ("before.json", "after.json", "result.json"))
            before.write_text(json.dumps(report()))
            candidate = report()
            candidate["samples"][0]["p95_ns"] = 300
            after.write_text(json.dumps(candidate))
            command = [sys.executable, str(script), "--baseline", str(before),
                       "--candidate", str(after), "--output", str(output)]
            self.assertEqual(subprocess.run(command, capture_output=True).returncode, 0)
            self.assertTrue(json.loads(output.read_text())["timing_review_required"])
            self.assertEqual(subprocess.run(command + ["--fail-on-regression"], capture_output=True).returncode, 1)
            candidate["samples"][0]["pixel_checksum"] = 456
            after.write_text(json.dumps(candidate))
            self.assertEqual(subprocess.run(command, capture_output=True).returncode, 1)
            self.assertFalse(json.loads(output.read_text())["contract_passed"])


if __name__ == "__main__":
    unittest.main()

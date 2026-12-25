from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "scripts"))
from observations import summarize


def record(stage, a, b):
    return f"OGEN_BOOT_V1 id=00050001 stage={stage:08x} a={a:016x} b={b:016x}"


def fixture():
    return [record(0x10, 0x54000000, 8), record(0x12, 0x30c50830, 13000000),
            record(0x13, 0x30d00800, 1), record(0x20, 0x54000000, 152763),
            record(0x32, 26000000, 13000000), record(0x31, 3, 8)]


class NativeObservationTests(unittest.TestCase):
    def test_unique_session_can_bind_an_otherwise_identical_cpu_snapshot(self):
        session = "0123456789abcdef0011223344556677"
        raw = bytes.fromhex(session)
        marker = record(1, int.from_bytes(raw[:8], "little"), int.from_bytes(raw[8:], "little"))
        after = [marker] + fixture() + [record(0x51, 0x30d81805, 0x40090000), record(0x55, 0x3ff, 12)]
        result = summarize(fixture(), after, session)
        self.assertTrue(result["diagnostic_session_matched"])
        self.assertTrue(result["native_execution_observed"])
        self.assertTrue(result["memory_translation_checks_passed"])
        self.assertEqual(result["native_table_pages"], 12)
        self.assertFalse(summarize(after, after, session)["native_execution_observed"])
        self.assertFalse(summarize([], after, "11" * 16)["native_execution_observed"])

    def test_session_boundary_never_mixes_other_boots_or_accepts_partial_memory_checks(self):
        session = "01" * 16
        marker = record(1, 0x0101010101010101, 0x0101010101010101)
        other = record(1, 0x0202020202020202, 0x0202020202020202)
        result = summarize([], [marker] + fixture() + [other, record(0x55, 0x3ff, 12)], session)
        self.assertTrue(result["native_execution_observed"])
        self.assertFalse(result["memory_translation_checks_passed"])
        with self.assertRaises(ValueError):
            summarize([], [marker] + fixture() + [marker] + fixture(), session)

    def test_cpu_identity_and_completed_reset_delay_remain_measured_not_assumed(self):
        session = "01" * 16
        marker = record(1, 0x0101010101010101, 0x0101010101010101)
        records = [marker] + fixture() + [record(0x14, 0x410fd034, 0x80000000)]
        result = summarize([], records, session)
        self.assertEqual(result["midr_at_entry"], 0x410fd034)
        self.assertFalse(result["reset_delay_completed"])
        result = summarize([], records + [record(0x42, 156000000, 13000000)], session)
        self.assertTrue(result["reset_delay_completed"])
        self.assertFalse(result["timed_completion_observed"], "A reset delay is not the 45-second visual test")

    def test_coherent_fresh_cpu_tree_and_render_records_confirm_execution_only(self):
        result = summarize([], fixture())
        self.assertTrue(result["native_execution_observed"])
        self.assertTrue(result["cpu_handoff_compatible"])
        self.assertEqual(result["entry_el"], 2)
        self.assertEqual(result["timer_hz"], 13000000)
        self.assertEqual(result["first_frame_ticks"], 26000000)
        self.assertEqual(result["last_frame_second"], 3)
        self.assertFalse(result["timed_completion_observed"])

    def test_hardware_survey_needs_fresh_session_elapsed_progress_and_controller_identity(self):
        session = "01" * 16
        marker = record(1, 0x0101010101010101, 0x0101010101010101)
        records = [marker] + fixture() + [record(0x60, 0x35, 0x5008), record(0x61, 0x8000, 1),
            record(0x62, 0x12, 0x57), record(0x63, 0x43b, 0x30),
            record(0x64, 0x11, 0x30), record(0x65, 0, 0), record(0x66, 1501, 195000000)]
        result = summarize([], records, session)
        self.assertTrue(result["watchdog_progress_verified"])
        self.assertTrue(result["gic_readonly_survey_verified"])
        self.assertFalse(result["reset_delay_completed"])
        for changed in (record(0x60, 0x34, 0x5008), record(0x66, 1501, 194999999), record(0x66, 0, 195000000)):
            self.assertFalse(summarize([], records + [changed], session)["watchdog_progress_verified"])
        for changed in (record(0x63, 0, 0), record(0x64, 0, 0xffffffff)):
            self.assertFalse(summarize([], records + [changed], session)["gic_readonly_survey_verified"])
        self.assertFalse(summarize([], records, "02" * 16)["gic_readonly_survey_verified"])
        self.assertFalse(summarize(records, records, session)["watchdog_progress_verified"])

    def test_stale_or_isolated_render_record_never_confirms_a_fresh_boot(self):
        for before, after in ((fixture(), fixture()), ([], [record(0x31, 0, 8)]), ([], [])):
            self.assertFalse(summarize(before, after)["native_execution_observed"])

    def test_irq_delivery_requires_a_fresh_complete_counter_and_successful_shutdown(self):
        session = "01" * 16
        records = [record(1, 0x0101010101010101, 0x0101010101010101)] + fixture() + [
            record(0x62, 0x12, 0x7904f4), record(0x63, 0x1143b, 0x3b),
            record(0x64, 0, 0x3b), record(0x65, 0, 0), record(0x70, 0xf, 13000000),
            record(0x71, 100, 13000000), record(0x72, 0, 1)]
        self.assertTrue(summarize([], records, session)["timer_irq_delivery_verified"])
        for changed in (record(0x71, 0, 13000000), record(0x71, 100, 0), record(0x72, 1, 1),
                        record(0x72, 0, 0), record(0x70, 0, 13000000), record(0x7e, 3, 0)):
            self.assertFalse(summarize([], records+[changed], session)["timer_irq_delivery_verified"])
        self.assertFalse(summarize(records, records, session)["timer_irq_delivery_verified"])

    def test_rng_probe_counts_never_attest_entropy_quality_or_expose_sample_bytes(self):
        session="01"*16
        records=[record(1,0x0101010101010101,0x0101010101010101)]+fixture()+[
            record(0x80,0xc2000238,0x74726e67),record(0x81,32,2048),record(0x82,0,1)]
        result=summarize([],records,session)
        self.assertTrue(result["firmware_rng_probe_passed"])
        self.assertFalse(result["entropy_quality_attested"])
        for changed in (record(0x80,0xc2000550,0x74726e67),record(0x81,31,2048),record(0x81,32,100),record(0x82,3,0)):
            self.assertFalse(summarize([],records+[changed],session)["firmware_rng_probe_passed"])
        self.assertFalse(summarize(records,records,session)["firmware_rng_probe_passed"])

    def test_conflicting_entry_el_and_tree_are_rejected(self):
        for changed in (record(0x10, 0x54000000, 12), record(0x10, 0x54000008, 8),
                        record(0x20, 0x54000000, 0x80001)):
            self.assertFalse(summarize([], fixture() + [changed])["native_execution_observed"])

    def test_mmu_cache_or_bad_timer_does_not_become_a_compatible_handoff(self):
        for changed in (record(0x12, 1, 13000000), record(0x12, 4, 13000000),
                        record(0x12, 0, 0), record(0x13, 4, 1), record(0x13, 0, 2)):
            result = summarize([], fixture() + [changed])
            self.assertTrue(result["native_execution_observed"])
            self.assertFalse(result["cpu_handoff_compatible"])

    def test_only_elapsed_counter_evidence_confirms_the_timed_end(self):
        for ticks, hz, expected in ((584999999, 13000000, False), (585000000, 13000000, True),
                                    (585000000, 0, False)):
            result = summarize([], fixture() + [record(0x41, ticks, hz)])
            self.assertEqual(result["timed_completion_observed"], expected)

    def test_malformed_and_unbounded_evidence_fails_closed(self):
        from device_support.probe_session import MAX_TRACE_RECORDS
        for invalid in (["Booting OKAY"], [record(0x10, 0, 0)] * (MAX_TRACE_RECORDS + 1), [None], "text"):
            with self.assertRaises(ValueError):
                summarize([], invalid)


if __name__ == "__main__":
    unittest.main()

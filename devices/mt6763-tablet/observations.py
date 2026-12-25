"""Interpret bounded T40 diagnostic records, never USB acknowledgements.

Freshness is a before/after difference, not cryptographic attestation. A record
already present in the baseline cannot confirm a new execution. No I/O here.
"""
import re
from device_support.probe_session import MAX_TRACE_RECORDS, words as session_words

RECORD = re.compile(r"OGEN_BOOT_V1 id=00050001 stage=([0-9a-f]{8}) a=([0-9a-f]{16}) b=([0-9a-f]{16})")


def session_stages(before, after, session=None):
    if any(not isinstance(records, list) or len(records) > MAX_TRACE_RECORDS
           or any(not isinstance(value, str) or RECORD.fullmatch(value) is None for value in records)
           for records in (before, after)):
        raise ValueError("Invalid or unbounded native console evidence")
    old = set(before)
    fresh = [record for record in after if record not in old]
    selected = fresh
    session_matched = None
    if session is not None:
        expected = session_words(session)
        matched = []
        active = False
        for record in after:
            parsed = tuple(int(value, 16) for value in RECORD.fullmatch(record).groups())
            if parsed[0] == 1:
                active = parsed[1:] == expected and record not in old
                if active and matched:
                    raise ValueError("Ambiguous diagnostic session records")
            if active:
                matched.append(record)
        selected = matched
        session_matched = bool(matched)
    stages = {}
    for record in selected:
        stage, a, b = (int(value, 16) for value in RECORD.fullmatch(record).groups())
        stages[stage] = (a, b)
    return fresh, stages, session_matched


def summarize(before, after, session=None):
    fresh, stages, session_matched = session_stages(before, after, session)
    address, level = stages.get(0x10, (0, 0))
    tree_address, tree_size = stages.get(0x20, (0, 0))
    entry_sctlr, timer_hz = stages.get(0x12, (None, 0))
    current_sctlr, current_level = stages.get(0x13, (None, 0))
    coherent_entry = (address == tree_address == 0x54000000 and level in (4, 8)
                      and 40 <= tree_size <= 0x80000)
    timer_valid = 1_000_000 <= timer_hz <= 1_000_000_000
    cpu_compatible = (coherent_entry and entry_sctlr is not None and entry_sctlr & 5 == 0
                      and current_sctlr is not None and current_sctlr & 5 == 0
                      and current_level == 1 and timer_valid)
    elapsed, render_rate = stages.get(0x32, (0, 0))
    duration, final_rate = stages.get(0x41, (0, 0))
    progress = stages.get(0x31)
    mmu_sctlr, _ = stages.get(0x51, (0, 0))
    mask, count = stages.get(0x55, (0, 0))
    midr, mpidr = stages.get(0x14, (None, None))
    reset_ticks, reset_hz = stages.get(0x42, (0, 0))
    mode, length = stages.get(0x60, (None, None))
    watchdog_status, _ = stages.get(0x61, (None, None))
    feeds, watchdog_ticks = stages.get(0x66, (0, 0))
    dist_control, dist_typer = stages.get(0x62, (None, None))
    dist_iidr, dist_pidr = stages.get(0x63, (None, None))
    redist_typer, redist_pidr = stages.get(0x64, (None, None))
    redist_control, redist_waker = stages.get(0x65, (None, None))
    gic_read = bool(session_matched and coherent_entry and dist_pidr is not None and redist_pidr is not None
                    and all(stage in stages for stage in (0x62, 0x63, 0x64, 0x65))
                    and dist_pidr & 0xf0 in (0x30, 0x40) and redist_pidr & 0xf0 in (0x30, 0x40))
    entry_sre, irq_hz = stages.get(0x70, (0, 0))
    irq_count, irq_ticks = stages.get(0x71, (0, 0))
    unexpected, irq_stopped = stages.get(0x72, (None, 0))
    irq_verified = bool(gic_read and cpu_compatible and entry_sre & 9 == 9 and irq_hz == timer_hz
                        and 100 <= irq_count <= 200 and timer_hz * 9 // 10 <= irq_ticks <= timer_hz * 2
                        and unexpected == 0 and irq_stopped == 1 and 0x7e not in stages)
    rng_command, rng_magic = stages.get(0x80, (0, 0))
    rng_blocks, rng_ones = stages.get(0x81, (0, 0))
    rng_error, rng_ready = stages.get(0x82, (None, 0))
    rng_responded = bool(session_matched and cpu_compatible and rng_command == 0xc2000238
                         and rng_magic == 0x74726e67 and rng_blocks == 32 and 1024 <= rng_ones <= 3072
                         and rng_error == 0 and rng_ready == 1)
    return {"fresh_records": fresh, "native_execution_observed": coherent_entry,
            "diagnostic_session_matched": session_matched,
            "entry_el": level // 4 if coherent_entry else None,
            "midr_at_entry": midr if coherent_entry else None,
            "mpidr_at_entry": mpidr if coherent_entry else None,
            "entry_sctlr": entry_sctlr, "el1_sctlr": current_sctlr,
            "dtb_address": tree_address if coherent_entry else None,
            "dtb_bytes": tree_size if coherent_entry else None,
            "timer_hz": timer_hz if timer_valid else None,
            "cpu_handoff_compatible": bool(cpu_compatible),
            "first_frame_ticks": elapsed if coherent_entry and render_rate == timer_hz and timer_valid else None,
            "last_frame_second": progress[0] if coherent_entry and progress is not None and progress[0] < 45 else None,
            "timed_completion_observed": bool(coherent_entry and timer_valid and final_rate == timer_hz
                                              and duration >= timer_hz * 45),
            "memory_translation_checks_passed": bool(session_matched and coherent_entry and mask == 0x3ff
                                                      and 1 <= count <= 32 and mmu_sctlr & 0x81005 == 0x81005),
            "native_table_pages": count if session_matched and mask == 0x3ff else None,
            "watchdog_mode": mode, "watchdog_length": length, "watchdog_status": watchdog_status,
            "watchdog_feed_count": feeds if session_matched else None,
            "watchdog_progress_ticks": watchdog_ticks if session_matched else None,
            "watchdog_progress_verified": bool(session_matched and coherent_entry and timer_valid
                                               and mode is not None and mode & 1 and feeds >= 2
                                               and watchdog_ticks >= timer_hz * 15),
            "gic_readonly_survey_verified": gic_read,
            "gic_distributor_control": dist_control, "gic_distributor_typer": dist_typer,
            "gic_distributor_iidr": dist_iidr, "gic_distributor_pidr2": dist_pidr,
            "gic_redistributor_typer": redist_typer, "gic_redistributor_pidr2": redist_pidr,
            "gic_redistributor_control": redist_control, "gic_redistributor_waker": redist_waker,
            "timer_irq_delivery_verified": irq_verified,
            "timer_irq_count": irq_count if session_matched and 0x71 in stages else None,
            "timer_irq_elapsed_ticks": irq_ticks if session_matched and 0x71 in stages else None,
            "timer_irq_unexpected": unexpected if session_matched else None,
            "gic_entry_sre": entry_sre if session_matched and 0x70 in stages else None,
            "timer_irq_error": list(stages[0x7e]) if 0x7e in stages else None,
            "firmware_rng_probe_passed": rng_responded,
            "firmware_rng_blocks": rng_blocks if session_matched and 0x81 in stages else None,
            "firmware_rng_probe_error": rng_error if session_matched and 0x82 in stages else None,
            "entropy_quality_attested": False,
            "reset_delay_completed": bool(session_matched and timer_valid and reset_hz == timer_hz
                                           and reset_ticks >= timer_hz * 12)}

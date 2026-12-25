"""Source boundary checks complement the real EL0 fault and host pixel tests."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]


def method(source, name):
    start = re.search(r"\bfn " + re.escape(name) + r"(?:<[^>]+>)?\(", source).start()
    body = source.index("{", start)
    depth = 1
    end = body + 1
    while depth:
        depth += (source[end] == "{") - (source[end] == "}")
        end += 1
    return source[body:end]


class DisplayRetirementTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.service = (ROOT / "kernel/src/service.rs").read_text()
        cls.interface = (ROOT / "kernel/src/interface.rs").read_text()
        cls.main = (ROOT / "kernel/src/main.rs").read_text()

    def test_fault_is_announced_before_cleanup_without_io_under_irq_guard(self):
        settle = method(self.service, "settle_vault_loss")
        self.assertLess(settle.index("self.announce_vault_loss()"),
                        settle.index("self.retire_lost_vault()"))
        announce = method(self.service, "announce_vault_loss")
        self.assertIn("InterruptGuard::new()", announce)
        self.assertLess(announce.index("advance_epoch()"), announce.index("FORCED_LOCK_EPOCH.store"))
        for forbidden in [".lock(", ".send(", "sleep", ".publish(", "revoke_all"]:
            self.assertNotIn(forbidden, announce)

    def test_empty_event_mailbox_cannot_bypass_restriction(self):
        # Isolate Client rather than Service's independent background poll.
        poll = method(self.service[self.service.index("impl Client {"):], "poll")
        self.assertLess(poll.index("self.security_barrier"), poll.index("EVENTS.pop()"))
        barrier = method(self.service, "security_barrier")
        self.assertIn("snapshot.retire_forced_lock", barrier)
        self.assertIn("ui.applied_projection", barrier)
        self.assertLess(self.main.rindex("client.security_barrier"),
                        self.main.index("interface.maintain(display, snapshot.view())"))

    def test_projection_provenance_not_only_epoch_guards_pixels(self):
        ready = method(self.interface, "projection_ready")
        self.assertIn("self.projection_epoch >= forced", ready)
        self.assertIn("!self.projection_locked", ready)
        self.assertIn("self.projection_epoch > forced", ready)
        self.assertIn("self.projection_ready()", method(self.interface, "security_current"))
        self.assertIn("!self.projection_ready()", method(self.interface, "input"))

    def test_cpu_stamp_is_captured_before_draw_and_rechecked_before_publish(self):
        render = method(self.interface, "refresh_inner")
        capture = render.index("self.capture_security(shell)")
        draw = render.index(".render_scanout(")
        first_compose = render.index(".compose(", draw)
        last_compose = render.rindex(".compose(")
        present = render.index("display.present_cover(self.state.screen_off())")
        self.assertLess(capture, draw)
        self.assertIn("self.security_current(stamp, shell)", render[draw:first_compose])
        self.assertIn("self.security_current(stamp, shell)", render[last_compose:present])
        self.assertIn("self.security_current(stamp, shell)", render[present:])
        self.assertIn("self.visible_security_revision = stamp.revision", render)
        self.assertNotIn("self.visible_security_revision = Self::security_key(shell)", render)
        self.assertNotIn("InterruptGuard", render)

    def test_gpu_cover_has_no_shell_and_stale_submission_cannot_commit_cache(self):
        cover = method(self.interface, "gpu_security_cover")
        self.assertIn("record_security_cover", cover)
        self.assertNotIn("shell", cover)
        render = method(self.interface, "refresh_gpu")
        submitted = render.index("let token = match gpu.submit(&frame)")
        committed = render.index("scene.commit(")
        self.assertIn("self.security_current(stamp, shell)", render[submitted:committed])
        self.assertIn("self.retire_gpu_frame", render[submitted:committed])


if __name__ == "__main__":
    unittest.main()

"""Bounded USB bootloader transport. Protocol replies outrank exit status.

No flashing or erasing is exposed here. A boot image is a separate, verified
artifact; transport success alone never proves that a native kernel ran.
"""
from dataclasses import dataclass
import re
import subprocess
import time


class FastbootError(RuntimeError):
    pass


def checked_reply(result):
    text = (result.stdout + result.stderr).replace("\r", "")
    if result.returncode or re.search(r"\bFAILED\b|\berror:", text, re.IGNORECASE):
        raise FastbootError(text.strip()[:2048] or "fastboot failed without a reply")
    return text


def variable(result, name):
    text = checked_reply(result)
    values = re.findall(r"^(?:\(bootloader\)\s*)?" + re.escape(name) + r":\s*(.*?)\s*$",
                        text, re.MULTILINE)
    if len(values) != 1 or not values[0]:
        raise FastbootError(f"Missing or ambiguous fastboot variable: {name}")
    return values[0]


def hexadecimal(value):
    if not re.fullmatch(r"(?:0x)?[0-9a-fA-F]{1,16}", value):
        raise FastbootError("Invalid fastboot hexadecimal size")
    return int(value, 16)


@dataclass
class Fastboot:
    executable: str
    serial: str

    def run(self, args, timeout=8):
        return subprocess.run([self.executable, "-s", self.serial, *args],
                              capture_output=True, text=True, timeout=timeout)

    def present(self):
        result = subprocess.run([self.executable, "devices", "-l"], capture_output=True,
                                text=True, timeout=5)
        if result.returncode:
            raise FastbootError("Cannot enumerate USB bootloader transports")
        # Serial comes from the explicitly selected USB ADB device. Never use
        # the first result or fall back to an unrelated connected device.
        return any(line.split()[:2] == [self.serial, "fastboot"]
                   for line in result.stdout.splitlines())

    def getvar(self, name, attempts=1):
        if not re.fullmatch(r"[a-z0-9:-]{1,80}", name) or not 1 <= attempts <= 3:
            raise ValueError("Invalid fastboot read")
        for attempt in range(attempts):
            result = self.run(["getvar", name])
            try:
                return variable(result, name)
            except FastbootError:
                if attempt + 1 == attempts:
                    raise
                # Only a read can be retried. A transfer/reboot is never retried
                # blindly after an uncertain reply.
                time.sleep(0.25)
        raise AssertionError("unreachable")

    def require_board(self, version, boot_bytes):
        if self.getvar("version-bootloader", attempts=3) != version:
            raise FastbootError("Bootloader version differs from the selected board evidence")
        if self.getvar("unlocked", attempts=3) not in ("yes", "true"):
            raise FastbootError("Bootloader did not confirm unlocked state")
        if hexadecimal(self.getvar("partition-size:boot")) != boot_bytes:
            raise FastbootError("Boot partition geometry differs from the selected board")

    def boot(self, image):
        if image.stat().st_size > hexadecimal(self.getvar("max-download-size")):
            raise FastbootError("Image exceeds bootloader transfer capacity")
        result = self.run(["boot", str(image)], timeout=50)
        text = checked_reply(result)
        if not re.search(r"Booting\s+OKAY", text):
            raise FastbootError("Bootloader did not acknowledge the boot command: " + text)
        return text

    def reboot(self):
        return checked_reply(self.run(["reboot"]))

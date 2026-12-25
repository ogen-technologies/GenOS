"""Full Rust trace/EP0 to production Python reader, with no physical USB."""
from pathlib import Path
import struct
import subprocess

from device_support import lab_usb

BOARD = Path(__file__).resolve().parent
SESSION = '42' * 16


def decode(wire, capacity):
    if (type(capacity) is not int or not 1 <= capacity <= lab_usb.MAX_RECORDS
            or not 44 < len(wire) <= 32 + lab_usb.MAX_REPORT):
        raise ValueError('Invalid native diagnostic capacity/envelope')
    info, body = wire[:32], wire[32:]
    if struct.unpack_from('<I', info, 8)[0] != len(body):
        raise ValueError('Rust fixture transport length differs')
    def control(request, offset, size):
        if request == 0x50 and offset == 0 and size == 32:
            return info
        if request == 0x51 and 0 <= offset < len(body) and 0 < size <= lab_usb.CHUNK:
            return body[offset:offset+size]
        raise ValueError('Unexpected fixture control request')
    captures = []
    report = lab_usb.receive(control, SESSION, preserve=captures.append)
    expected = ['OGEN_BOOT_V1 id=00050001 stage=00000001 a=4242424242424242 b=4242424242424242']
    expected += [f'OGEN_BOOT_V1 id=00050001 stage={0x400+i:08x} a={i:016x} b={i^0xffffffffffffffff:016x}'
                 for i in range(1, capacity)]
    if (report['records'] != expected or len(captures) != 1
            or lab_usb.decode_capture(captures[0], SESSION) != report
            or lab_usb.replay(report, SESSION) != report):
        raise ValueError('Native full-ring receive/capture/replay differs')
    return {'records': capacity, 'bytes': report['bytes'], 'transport_limit': lab_usb.MAX_REPORT,
            'encoder': 'native-Rust-ring-and-EP0', 'decoder': 'production-Python-reader',
            'capture_replay_identical': True, 'device_mutations': False,
            'native_hardware_tested': False}


def run(capacity):
    # Reuse the board's existing host cache. No alternate target tree or USB tool.
    try:
        subprocess.run(['cargo', 'build', '--offline', '--locked', '--manifest-path',
                        str(BOARD/'port/Cargo.toml'), '--example', 'diagnostic_wire'],
                       check=True, capture_output=True, timeout=120)
        result = subprocess.run([str(BOARD/'port/target/debug/examples/diagnostic_wire')],
                                check=True, capture_output=True, timeout=10)
    except subprocess.SubprocessError as error:
        raise ValueError('Rust USB acceptance fixture failed or exceeded its deadline') from error
    return decode(result.stdout, capacity)

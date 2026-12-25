"""Test-only QEMU display observer. RFB raw pixels over a private Unix socket.

Unlike guest memory/readback, this observes the EGL frontend's displayed frame.
No network listener, authentication secret or arbitrary server is supported.
"""
import socket
import struct
from pathlib import Path
import threading
import time
from ppm_to_png import convert


class Scanout:
    """One bounded full-frame buffer; local test transport, never device memory."""
    def __init__(self, guest, dimensions=(480, 800)):
        width, height = dimensions
        self.dimensions = dimensions
        peer = self.peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        peer.settimeout(5)
        peer.connect(guest.scanout_path)
        def receive(size):
            result = bytearray()
            while len(result) < size:
                block = peer.recv(size-len(result))
                if not block: raise AssertionError('RFB disconnected')
                result.extend(block)
            return bytes(result)
        assert receive(12) == b'RFB 003.008\n'
        peer.sendall(b'RFB 003.008\n')
        security = receive(receive(1)[0])
        assert 1 in security, 'Private QEMU observer requires local unauthenticated RFB'
        peer.sendall(b'\x01')
        assert receive(4) == bytes(4)
        peer.sendall(b'\x01')
        header = receive(24)
        assert struct.unpack('>HH', header[:4]) == dimensions
        name_length = struct.unpack('>I', header[20:24])[0]
        assert name_length <= 4096
        receive(name_length)
        # 32-bit little-endian XRGB8888, true colour; raw rectangles only.
        peer.sendall(b'\0\0\0\0' + struct.pack('>BBBBHHHBBBxxx',32,24,0,1,255,255,255,16,8,0))
        peer.sendall(struct.pack('>BBHi',2,0,1,0))
        self.receive = receive

    def frame(self):
        width, height = self.dimensions
        peer, receive = self.peer, self.receive
        peer.sendall(struct.pack('>BBHHHH',3,0,0,0,width,height))
        kind = receive(4)
        assert kind[0] == 0, kind
        rectangles = struct.unpack('>H', kind[2:4])[0]
        assert 0 < rectangles <= 4096
        pixels = bytearray(width*height*3)
        coverage = bytearray(width*height)
        for _ in range(rectangles):
            x,y,w,h,encoding = struct.unpack('>HHHHi',receive(12))
            assert encoding == 0 and w and h and x+w <= width and y+h <= height
            raw = receive(w*h*4)
            for row in range(h):
                source = raw[row*w*4:(row+1)*w*4]
                at = ((y+row)*width+x)*3
                pixels[at:at+w*3:3] = source[2::4]
                pixels[at+1:at+w*3:3] = source[1::4]
                pixels[at+2:at+w*3:3] = source[0::4]
                coverage[(y+row)*width+x:(y+row)*width+x+w] = b'\x01'*w
        assert all(coverage), 'Incomplete display capture'
        return pixels

    def close(self):
        self.peer.close()


class Observation:
    """Continuously sample QEMU's frontend while the main thread sends input.

    RFB is sampled feedback, not every GPU frame and not a panel/FPS sensor.
    Store counters only; memory is independent of duration.
    """
    def __init__(self, guest):
        self.scanout = Scanout(guest)
        self.stop = threading.Event()
        self.ready = threading.Event()
        self.samples = 0
        self.black = 0
        self.minimum_peak = 255
        self.max_gap_ms = 0.0
        self.error = None
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()
        if not self.ready.wait(5):
            self.close()
            raise AssertionError('No scanout sample before interaction')
        if self.error:
            self.close()
            raise self.error

    def _run(self):
        last = time.monotonic()
        try:
            while not self.stop.is_set():
                pixels = self.scanout.frame()
                now = time.monotonic()
                self.max_gap_ms = max(self.max_gap_ms, (now-last)*1000)
                last = now
                peak = max(pixels)
                self.minimum_peak = min(self.minimum_peak, peak)
                self.black += int(peak <= 4)
                self.samples += 1
                self.ready.set()
        except Exception as error:
            self.error = error
            self.ready.set()

    def close(self):
        self.stop.set()
        self.thread.join(6)
        self.scanout.close()
        if self.thread.is_alive():
            raise AssertionError('Scanout observer failed to stop')
        if self.error:
            raise self.error
        return {'samples': self.samples, 'black_samples': self.black,
                'minimum_peak_rgb': self.minimum_peak,
                'max_sample_gap_ms': round(self.max_gap_ms, 2),
                'every_frame_observed': False}


def capture(guest, name, dimensions=(480, 800), *, expect_blank=False):
    scanout = Scanout(guest, dimensions)
    try:
        pixels = scanout.frame()
    finally:
        scanout.close()
    if expect_blank: assert not any(pixels), 'Sleeping display exposes pixels'
    else: assert len(set(pixels)) > 10, 'Blank display'
    width, height = dimensions
    path = Path('artifacts')/(name+'.ppm')
    try:
        path.write_bytes(f'P6\n{width} {height}\n255\n'.encode()+pixels)
        convert(path,path.with_suffix('.png'))
    finally: path.unlink(missing_ok=True)
    return pixels

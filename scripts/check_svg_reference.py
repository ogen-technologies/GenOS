#!/usr/bin/env python3
"""Compare static SVG rasterization against host librsvg/Cairo (no device IO).

Requires python3-gi, gir1.2-rsvg-2.0, python3-cairo and Pillow. Reports premultiplied
RGBA error instead of treating antialiaser differences as equal bit patterns.
"""
import json
from pathlib import Path
import subprocess
import tempfile
import gi
import cairo
from PIL import Image

gi.require_version('Rsvg', '2.0')
from gi.repository import Rsvg
ROOT=Path(__file__).resolve().parents[1]
TOOL=ROOT/'target/release/gen-vector-tool'
REPORT=ROOT/'artifacts/svg-v2/reference.json'

def reference(source, side):
    handle=Rsvg.Handle.new_from_data(source)
    surface=cairo.ImageSurface(cairo.FORMAT_ARGB32,side,side)
    rect=Rsvg.Rectangle();rect.x=rect.y=0;rect.width=rect.height=side
    handle.render_document(cairo.Context(surface),rect)
    surface.flush();data=bytes(surface.get_data())
    return [(data[i+2],data[i+1],data[i],data[i+3]) for i in range(0,len(data),4)]

def run():
    fixtures=list((ROOT/'crates/ui/assets/icons/system').glob('*.svg'))
    extra=ROOT/'crates/vector/tests/fixtures'
    fixtures+=list(extra.glob('*.svg'))
    records=[]
    with tempfile.TemporaryDirectory(prefix='ogen-svg-reference-') as folder:
        for path in fixtures:
            source=path.read_bytes().replace(b'currentColor',b'#ffffff')
            temp=Path(folder)/'input.svg';temp.write_bytes(source)
            for side in (24,56,168):
                out=Path(folder)/'actual.png'
                subprocess.run([str(TOOL),'render',str(temp),str(out),str(side),str(side)],check=True,capture_output=True)
                actual=list(Image.open(out).convert('RGBA').getdata())
                actual=[tuple((v*a+127)//255 for v in (r,g,b))+(a,) for r,g,b,a in actual]
                expected=reference(source,side)
                errors=[abs(a-b) for p,q in zip(actual,expected) for a,b in zip(p,q)]
                mean=sum(errors)/len(errors)
                record={'asset':path.name,'side':side,'mean_channel_error':round(mean,4),'max_channel_error':max(errors),'different_pixels':sum(p!=q for p,q in zip(actual,expected))}
                records.append(record)
                # Mean coverage error <= 1% of an 8-bit channel, including edges.
                # Individual subpixel edge values legitimately differ by renderer.
                if mean>2.55:raise AssertionError(record)
    REPORT.parent.mkdir(parents=True,exist_ok=True);REPORT.write_text(json.dumps({'reference':'librsvg/Cairo','cases':records},indent=2)+'\n')
    print(f'PASS {len(records)} SVG comparisons; worst mean {max(r["mean_channel_error"] for r in records)} / 255')
if __name__=='__main__':run()

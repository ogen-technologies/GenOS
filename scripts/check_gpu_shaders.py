#!/usr/bin/env python3
"""Compile/link trusted TGSI shaders on host llvmpipe, without a GPU or device.

Uses the installed VirGLRenderer C ABI and LINK_SHADER protocol, never a network
download. Protocol reference: chromiumos/third_party/virglrenderer/src/virgl_protocol.h.
This checks actual GL linkage, not scanout, pixel agreement or GPU performance.
"""
import argparse
import ctypes as c
import ctypes.util
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
from qemu_common import ROOT
from graphics_backend import cache_environment

class Callbacks(c.Structure):
    # Version two stops at get_drm_fd. EGL handles context callbacks internally.
    _fields_=[('version',c.c_int),('fence',c.c_void_p),('create',c.c_void_p),
              ('destroy',c.c_void_p),('current',c.c_void_p),('drm',c.c_void_p)]

def worker(library):
    lib=c.CDLL(library);cb=Callbacks();cb.version=2;cookie=c.c_int(1)
    lib.virgl_renderer_init.argtypes=[c.c_void_p,c.c_int,c.POINTER(Callbacks)]
    lib.virgl_renderer_init.restype=c.c_int
    lib.virgl_renderer_context_create.argtypes=[c.c_uint,c.c_uint,c.c_char_p]
    lib.virgl_renderer_context_create.restype=c.c_int
    lib.virgl_renderer_submit_cmd.argtypes=[c.c_void_p,c.c_int,c.c_int]
    lib.virgl_renderer_submit_cmd.restype=c.c_int
    lib.virgl_renderer_context_destroy.argtypes=[c.c_uint]
    lib.virgl_renderer_cleanup.argtypes=[c.c_void_p]
    if lib.virgl_renderer_init(c.byref(cookie),1|8,c.byref(cb))!=0:
        raise RuntimeError('Surfaceless software EGL unavailable')
    created=False
    try:
        if lib.virgl_renderer_context_create(1,4,b'ogen')!=0:raise RuntimeError('VirGL context unavailable')
        created=True
        def submit(opcode,kind,payload):
            wire=struct.pack('<I',opcode|(kind<<8)|((len(payload)//4)<<16))+payload
            buffer=c.create_string_buffer(wire)
            if lib.virgl_renderer_submit_cmd(buffer,1,len(wire)//4)!=0:raise RuntimeError('Rejected shader/protocol command')
        folder=ROOT/'kernel/src/drivers/shaders';sources={}
        for handle,path in enumerate([folder/'ui.vert.tgsi',*sorted(folder.glob('*.frag.tgsi'))],10):
            source=path.read_bytes();sources[path.name]=hashlib.sha256(source).hexdigest()
            text=source+b'\0';padded=text+bytes((-len(text))%4)
            submit(1,4,struct.pack('<5I',handle,int('.frag.'in path.name),len(text),8192,0)+padded)
            if handle>10:submit(52,0,struct.pack('<6I',10,handle,0,0,0,0))
        gl=c.CDLL(ctypes.util.find_library('GL')or'libGL.so.1')
        gl.glGetString.argtypes=[c.c_uint];gl.glGetString.restype=c.c_char_p
        gl.glIsProgram.argtypes=[c.c_uint];gl.glIsProgram.restype=c.c_ubyte
        gl.glGetProgramiv.argtypes=[c.c_uint,c.c_uint,c.POINTER(c.c_int)]
        programs=[]
        for handle in range(1,257):
            if gl.glIsProgram(handle):
                status=c.c_int();gl.glGetProgramiv(handle,0x8b82,c.byref(status))
                if status.value!=1:raise RuntimeError('GL program link failed')
                programs.append(handle)
        if len(programs)!=len(sources)-1:raise RuntimeError('Not every shader pair linked a real GL program')
        renderer=gl.glGetString(0x1f01)
        if not renderer or b'llvmpipe'not in renderer.lower():raise RuntimeError('Expected software-only renderer')
        print(json.dumps({'schema':1,'kind':'software-egl-shader-link','passed':True,
            'renderer':renderer.decode(),'programs_linked':len(programs),'shader_sha256':sources,
            'hardware_gpu_tested':False,'device_mutations':False}),flush=True)
    finally:
        if created:lib.virgl_renderer_context_destroy(1)
        lib.virgl_renderer_cleanup(c.byref(cookie))

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--output',type=Path)
    p.add_argument('--worker',help=argparse.SUPPRESS);args=p.parse_args()
    if args.worker:worker(args.worker);return
    local=sorted((ROOT/'.tools/qemu/usr/lib/x86_64-linux-gnu').glob('libvirglrenderer.so.*'))
    library=str(local[-1])if local else ctypes.util.find_library('virglrenderer')
    if not library:p.error('Installed libvirglrenderer is required; no download is performed')
    env=cache_environment();env.update(EGL_PLATFORM='surfaceless',LIBGL_ALWAYS_SOFTWARE='1',GALLIUM_DRIVER='llvmpipe')
    result=subprocess.run([sys.executable,str(Path(__file__).resolve()),'--worker',library],env=env,cwd=ROOT,
        capture_output=True,text=True,timeout=30,check=True)
    if any(s in result.stderr for s in ('Shader failed','Illegal shader','failed to link','Dropping rendering')):
        raise RuntimeError(result.stderr)
    report=json.loads(result.stdout)
    if args.output:args.output.parent.mkdir(parents=True,exist_ok=True);args.output.write_text(json.dumps(report,indent=2)+'\n')
    print('PASS:',report['programs_linked'],'real GL programs linked on',report['renderer'])

if __name__=='__main__':main()

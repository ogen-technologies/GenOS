"""Initial public v6 tiler workspace ABI, never a GPU submission or admission."""
import struct
import port
from gpu_descriptors import load_v6, pack, enum

CASES=((1,1,4096), (17,19,8192), (800,1280,65536),
       (1440,3200,1024**2), (4095,4095,16*1024**2),
       (4096,1,4096), (1,4096,4096), (65536,65536,256*1024**2))


def reference():
    tree=load_v6()[0]
    rows=[]
    for width,height,size in CASES:
        heap=pack(tree,'Tiler Heap',{'Size':size,'Base':0x300000,
            'Bottom':0x300000,'Top':0x300000+size})
        # The pinned JM driver chooses FF with >=8 levels, clearing bit 0
        # when either dimension reaches 4096. CSF layouts are not used.
        context=pack(tree,'Tiler Context',{
            'Hierarchy Mask':0xfe if max(width,height)>=4096 else 0xff,
            'Sample Pattern':enum(tree,'Sample Pattern','Single-sampled'),
            'FB Width':width,'FB Height':height,'Heap':0x100100})
        words=[width,height,size,*struct.unpack('<4Q',heap.to_bytes(32,'little')),
               *struct.unpack('<24Q',context.to_bytes(192,'little'))]
        rows.append(' '.join(f'{v:016x}' for v in words))
    return '\n'.join(rows)+'\n'


def run():
    if (port.BOARD/'reference/gpu-tiler-workspace.hex').read_text()!=reference():
        raise ValueError('Tiler workspace differs from pinned v6 ABI')
    return {'kind':'pinned-gpu-tiler-workspace-abi','passed':True,
            'cases':len(CASES),'native_staging_bytes':240,
            'device_mutations':False,'native_hardware_tested':False,
            'tiler_submission_qualified':False,'scanout_used':False}

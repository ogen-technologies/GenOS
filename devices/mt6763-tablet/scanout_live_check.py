"""Exact stock CPU address write, in synthetic memory, never hardware proof.

The reviewed window is the non-CMDQ branch inside ovl_layer_config. It writes
ADDR and issues DSB without stopping OVL. Latch latency/visible stability remain
physical qualification requirements; no active-bank or vblank claim is made.
"""
import hashlib
import struct
import sys
import port
import touch_check


def inspect(raw,symbols):
    names={name:at for name,_kind,at in symbols}
    if (hashlib.sha256(raw).hexdigest()!=touch_check.KERNEL_SHA256
            or names.get('ovl_layer_config')!=0x5ac700):
        raise ValueError('Exact stock live-address configuration required')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X19,UC_ARM64_REG_X20,
                                    UC_ARM64_REG_X24,UC_ARM64_REG_X25,UC_ARM64_REG_PC)
    base=touch_check.VIRTUAL_BASE;ovl=0x14008000;scratch=0x60000000
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
    cpu.mem_map(ovl,4096);cpu.mem_map(scratch,4096)
    writes=[]
    def instruction(_cpu,address,_size,_data):
        offset=address-base
        if offset==0x5ad254:cpu.emu_stop();return
        if offset!=0x5ad0ec and not 0x5ad1ac<=offset<0x5ad1c4:
            raise ValueError('Live-address oracle left its reviewed CPU window')
    def write(_cpu,_access,address,size,value,_data):
        writes.append((address,size,value))
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    cases=[]
    for layer in (0,3):
        for output in range(3):
            for offset in (0,128):
                address=0x7f140000+output*4096000
                cpu.mem_write(ovl+12,struct.pack('<I',1))
                cpu.mem_write(scratch+0x18,struct.pack('<I',address))
                for reg,value in ((UC_ARM64_REG_X19,0),(UC_ARM64_REG_X20,scratch),
                        (UC_ARM64_REG_X24,offset),(UC_ARM64_REG_X25,ovl+layer*32)):
                    cpu.reg_write(reg,value)
                writes.clear()
                cpu.emu_start(base+0x5ad0ec,base+0x5ad254,timeout=100000,count=16)
                if (cpu.reg_read(UC_ARM64_REG_PC)!=base+0x5ad254
                        or writes!=[(ovl+0xf40+layer*32,4,address+offset)]
                        or bytes(cpu.mem_read(ovl+12,4))!=struct.pack('<I',1)):
                    raise ValueError('Stock address update stopped or changed a foreign register')
                cases.append({'layer':layer,'output':output,'offset':offset,'writes':list(writes)})
    return {'schema':1,'kernel_sha256':touch_check.KERNEL_SHA256,'cases':cases,
            'ovl_enable_untouched':True,'code_window':[0x5ad0ec,0x5ad1ac,0x5ad1c4,0x5ad254],
            'native_hardware_tested':False,'active_bank_verified':False,'vblank_verified':False}

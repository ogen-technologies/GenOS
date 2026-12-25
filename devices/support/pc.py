"""q35/OVMF adapter: signed kernel in a Rust UEFI loader, disposable EFI vars.

This adapter has no raw-device, firmware-variable or physical installation path.
A QEMU result never qualifies an arbitrary physical PC or controller.
"""
import fcntl,hashlib,json,os,shutil,stat,subprocess
from pathlib import Path
from .catalog import ROOT
from .artifacts import verify_image
from . import pc_payload, pc_display

def kvm_available():
    """Read the stable Linux API version; never change permissions or modules."""
    try:
        descriptor=os.open('/dev/kvm',os.O_RDWR|os.O_CLOEXEC)
    except OSError:return False
    try:
        return fcntl.ioctl(descriptor,0xAE00,0)==12  # KVM_GET_API_VERSION
    except OSError:return False
    finally:os.close(descriptor)

def select_acceleration(requested='auto'):
    if requested=='tcg':return 'tcg'
    if requested not in ('auto','kvm'):raise ValueError('PC acceleration must be auto, kvm or tcg')
    if kvm_available():return 'kvm'
    if requested=='kvm':raise ValueError('KVM is inaccessible; use --accel tcg or make /dev/kvm available')
    return 'tcg'

def encoded_path(path):
    return str(Path(path).resolve()).replace(',', ',,')

def private_parents(path,*,require_private=True):
    """Reject aliases and writable foreign parents; no same-UID race claim."""
    path=Path(path).absolute()
    if '..'in path.parts:raise ValueError('Unnormalized PC fixture path')
    private=False
    for parent in (path,*path.parents):
        info=parent.lstat()
        if not stat.S_ISDIR(info.st_mode):raise ValueError('PC fixture parent is not a direct directory')
        if not private and require_private:
            if info.st_uid!=os.geteuid():raise ValueError('PC fixture parent belongs to another owner')
            private=info.st_uid==os.geteuid() and info.st_mode&0o077==0
    if require_private and not private:raise ValueError('PC fixture requires a private owned parent')

def owned_cache_directory(path):
    path=Path(path).absolute()
    if not path.is_relative_to(ROOT):raise ValueError('PC cache escaped the repository')
    private_parents(ROOT,require_private=False)
    current=ROOT
    for component in path.relative_to(ROOT).parts:
        current/=component
        try:os.mkdir(current,0o700)
        except FileExistsError:pass
        info=current.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid!=os.geteuid():raise ValueError('PC cache is not an owned directory')
    path.chmod(0o700)
    private_parents(path)

def owned_regular(path,*,size=None):
    info=Path(path).lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink!=1 or info.st_uid!=os.geteuid()
        or (size is not None and info.st_size!=size)):
        raise ValueError('PC fixture file must be regular, exclusive, owned and correctly sized')
    return info

def prepare(recipe,kernel=None):
    cache=ROOT/'target/uefi';owned_cache_directory(cache)
    # Cargo's build lock ends before copying its output. Hold composition
    # ownership through signature/EFI/manifest publication across all recipes.
    descriptor=os.open(cache/'.package.lock',os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW,0o600)
    with os.fdopen(descriptor,'a')as lock:
        owned_regular(cache/'.package.lock')
        fcntl.flock(lock,fcntl.LOCK_EX)
        return _prepare(recipe,kernel)

def prepared_path(recipe, kernel_sha256):
    key=hashlib.sha256(('boot-payload-v1:'+kernel_sha256+recipe.bsp_sha256+recipe.display.key).encode()).hexdigest()
    return ROOT/'target/boot'/recipe.variant.namespace/'uefi'/key

def validate_prepared(recipe, prepared, *, kernel_sha256=None):
    """Read-only validation, shared by launch and prebuilt-only observers."""
    private_parents(prepared)
    prepared=Path(prepared).resolve(strict=True)
    record=json.loads(pc_payload.regular(prepared/'manifest.json',16384))
    if (type(record.get('schema'))is not int or record['schema']not in (1,2)
        or record.get('kind')!='ogen-qemu-uefi-fixture' or record.get('device')!=recipe.device.id
        or record.get('bsp_sha256')!=recipe.bsp_sha256 or record.get('display')!=recipe.display.key):
        raise ValueError('UEFI fixture target/BSP changed')
    loader=pc_payload.regular(prepared/'esp/EFI/BOOT/BOOTX64.EFI',32*1024*1024)
    original=pc_payload.regular(prepared/'kernel.elf',64*1024*1024)
    if (hashlib.sha256(loader).hexdigest()!=record.get('loader_sha256')
        or hashlib.sha256(original).hexdigest()!=record.get('kernel_sha256')
        or kernel_sha256 is not None and record.get('kernel_sha256')!=kernel_sha256):
        raise ValueError('UEFI fixture changed')
    if record['schema']==2:
        pc_payload.verify(prepared,record.get('boot_payload'))
    elif 'boot_payload'in record:
        raise ValueError('Legacy EFI contract cannot claim a transformed payload')
    return record

def existing_prepared(recipe,kernel=None):
    """Find an already prepared exact image; never compile, transform or sign."""
    kernel=Path(kernel or recipe.image)
    metadata=verify_image(kernel,recipe)
    digest=hashlib.sha256(pc_payload.regular(kernel,64*1024*1024)).hexdigest()
    if digest!=metadata['sha256']:raise ValueError('Selected PC image changed during lookup')
    directory=prepared_path(recipe,digest)
    validate_prepared(recipe,directory,kernel_sha256=digest)
    return directory

def _prepare(recipe,kernel=None):
    if recipe.device.architecture!='x86_64' or recipe.device.deployment.adapter!='qemu-uefi':
        raise ValueError('Explicit x86-64 UEFI reference required')
    kernel=Path(kernel or recipe.image)
    metadata=verify_image(kernel,recipe)
    original=pc_payload.regular(kernel,64*1024*1024)
    digest=hashlib.sha256(original).hexdigest()
    if digest!=metadata['sha256']:raise ValueError('Selected PC image changed during preparation')
    signer=ROOT/'target/debug/gen-pc-image'
    if not signer.is_file():raise ValueError('Build gen-pc-image before packaging the signed UEFI fixture')
    directory=prepared_path(recipe,digest)
    owned_cache_directory(directory)
    frozen=directory/'kernel.elf'
    if not frozen.exists():
        with frozen.open('xb') as out:out.write(original)
        frozen.chmod(0o400)
    if hashlib.sha256(frozen.read_bytes()).hexdigest()!=digest:raise ValueError('Frozen kernel changed')
    payload=pc_payload.create(directory,signer)
    boot_kernel=directory/'kernel.boot.elf'
    signed=directory/'signature'
    if not signed.exists():subprocess.run([str(signer),'--disposable-fixture',str(boot_kernel),str(signed)],cwd=ROOT,check=True)
    env=dict(os.environ,GEN_OS_PC_LAYOUT=str(recipe.device.manifest.parent/"boot_layout.rs"),GEN_OS_KERNEL_ELF=str(boot_kernel.resolve()),GEN_OS_KERNEL_PUBLIC=str(signed/'kernel.pub'),GEN_OS_KERNEL_SIGNATURE=str(signed/'kernel.sig'),GEN_OS_PC_WIDTH=str(recipe.display.width),GEN_OS_PC_HEIGHT=str(recipe.display.height),RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft"')
    inference=recipe.variant.name in ('inference-preview','inference-2b-preview','inference-avx2-preview')
    env['GEN_OS_PC_INFERENCE']='1' if inference else '0'
    subprocess.run([os.environ.get('CARGO','cargo'),'build','--offline','--locked','--release','--target','x86_64-unknown-uefi','--target-dir',str(ROOT/'target/uefi'),'-p','ogen-uefi-loader'],cwd=ROOT,env=env,check=True)
    loader=ROOT/'target/uefi/x86_64-unknown-uefi/release/BOOTX64.efi'
    esp=directory/'esp';destination=esp/'EFI/BOOT/BOOTX64.EFI';owned_cache_directory(destination.parent)
    shutil.copyfile(loader,destination)
    loader_bytes=pc_payload.regular(destination,32*1024*1024)
    record={'schema':2,'kind':'ogen-qemu-uefi-fixture','architecture':'x86_64','device':recipe.device.id,'bsp_sha256':recipe.bsp_sha256,'display':recipe.display.key,'kernel_sha256':digest,'boot_payload':payload,'loader_sha256':hashlib.sha256(loader_bytes).hexdigest(),'public_key_sha256':hashlib.sha256((signed/'kernel.pub').read_bytes()).hexdigest(),'kernel_signature_sha256':hashlib.sha256((signed/'kernel.sig').read_bytes()).hexdigest(),'kernel_signature_enforced_by_loader':True,'kernel_signature_observed':False,'signer_scope':'disposable-qemu-fixture','firmware_signature_qualified':False,'physical_installation_admitted':False}
    if inference:record['inference_profile']='cpu-avx2-8g'if recipe.variant.name=='inference-avx2-preview'else'cpu-sse2-8g'
    (directory/'manifest.json').write_text(json.dumps(record,indent=2)+'\n')
    return directory

def disk():
    path=ROOT/'state/devices/qemu-x86-64-uefi/suite-0309/system.img'
    owned_cache_directory(path.parent)
    try:
        with path.open('xb') as f:os.fchmod(f.fileno(),0o600);f.truncate(64*1024*1024);f.flush();os.fsync(f.fileno())
    except FileExistsError:pass
    owned_regular(path,size=64*1024*1024)
    return path

def command(recipe,prepared,system_disk,*,network=True,headless=False,serial='stdio',qmp=None,allow_reboot=False,acceleration='tcg',frontend='gtk'):
    if recipe.device.deployment.adapter!='qemu-uefi':raise ValueError('UEFI reference recipe required')
    if acceleration not in ('tcg','kvm'):raise ValueError('Explicit PC accelerator required')
    record=validate_prepared(recipe,prepared)
    prepared=Path(prepared).resolve(strict=True)
    executable=os.environ.get('QEMU_X86') or shutil.which('qemu-system-x86_64')
    ovmf=Path(os.environ.get('OVMF_DIR',ROOT/'.tools/qemu/usr/share/OVMF'))
    code=ovmf/'OVMF_CODE_4M.secboot.fd';template=ovmf/'OVMF_VARS_4M.fd'
    if not executable or not code.is_file() or not template.is_file():raise ValueError('Pinned QEMU x86/OVMF tooling unavailable')
    variables=prepared/'OVMF_VARS.secboot.fd'
    size=template.stat().st_size
    if not 0<size<=4*1024*1024:raise ValueError('Unbounded OVMF variable template')
    try:
        descriptor=os.open(variables,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
    except FileExistsError:pass
    else:
        with os.fdopen(descriptor,'wb')as output:
            output.write(template.read_bytes());output.flush();os.fsync(output.fileno())
    owned_regular(variables,size=size)
    os.chmod(variables,0o600,follow_symlinks=False)
    system_disk=Path(system_disk)
    if system_disk.is_symlink():raise ValueError('Symlink is not an owned disposable disk')
    system_disk=system_disk.resolve(strict=True)
    private_parents(system_disk.parent)
    owned_regular(system_disk)
    if not system_disk.is_file() or not 4*1024*1024<=system_disk.stat().st_size<=128*1024*1024:raise ValueError('Bounded regular disposable disk required')
    cpu='max' if 'pc-rdseed' in recipe.features else recipe.device.deployment.cpu
    # GTK repainting a wide scanout must not hold up the system disk's queue.
    # A sleeping I/O thread owns just that queue, with adaptive polling disabled.
    separate_io = not headless and 'pc-external-selftest' not in recipe.features
    system_device = 'virtio-blk-pci,drive=system0,disable-legacy=on,addr=0x4'
    if separate_io:
        system_device += ',iothread=system-io'
    args=[str(executable),'-machine',recipe.device.deployment.machine+',smm=on','-accel',acceleration,'-cpu',cpu,'-smp','1','-m','512M','-rtc','base=utc','-vga','none','-device',f'VGA,romfile=,vgamem_mb={32 if recipe.display.framebuffer_bytes>16*1024*1024 else 16},xres={recipe.display.width},yres={recipe.display.height}','-nic','none','-monitor','none','-serial',serial,'-display',pc_display.option(pc_display.select(frontend, headless)),
          '-drive',f'if=pflash,unit=0,format=raw,readonly=on,file={encoded_path(code)}','-drive',f'if=pflash,unit=1,format=raw,file={encoded_path(variables)}',
          '-drive',f'if=none,id=system0,format=raw,cache=none,file={encoded_path(system_disk)}','-device',system_device,
          '-drive',f'if=none,id=esp0,format=raw,readonly=on,file=fat:ro:{encoded_path(prepared/"esp")}','-device','virtio-blk-pci,drive=esp0,disable-legacy=on,addr=0x5,bootindex=1',
          '-object','rng-random,id=entropy0,filename=/dev/urandom','-device','virtio-rng-pci,rng=entropy0,disable-legacy=on,addr=0x6',
          '-device','virtio-keyboard-pci,addr=0x7','-device','virtio-tablet-pci,addr=0x8']
    if separate_io:
        args += ['-object', 'iothread,id=system-io,poll-max-ns=0']
    if recipe.variant.name in ('inference-preview','inference-2b-preview','inference-avx2-preview'):
        from .pc_inference import model
        avx=recipe.variant.name=='inference-avx2-preview'
        if record.get('inference_profile')!=('cpu-avx2-8g'if avx else'cpu-sse2-8g'):raise ValueError('Explicit inference loader profile required')
        args[args.index('-m')+1]='8G'
        args[args.index('-cpu')+1]='qemu64,-avx,-avx2,-xsave,-fma'
        if avx:args[args.index('-cpu')+1]='max,-avx512f,-avx512vl,-avx512bw,-avx512dq'
        args+=['-device',f'loader,file={encoded_path(model(recipe.variant.name))},addr=0x180000000,force-raw=on']
    if network:args+=['-netdev','user,id=network0','-device',('e1000e,netdev=network0,addr=0x9,romfile=' if 'pc-e1000e' in recipe.features or 'pc-external-selftest' in recipe.features else 'virtio-net-pci,netdev=network0,disable-legacy=on,addr=0x9,romfile=')]
    if 'pc-nvme-selftest' in recipe.features:
        args += ['-drive', f'if=none,id=nvmefixture,format=raw,readonly=on,file=fat:ro:{encoded_path(prepared/"esp")}',
                 '-device', 'nvme,id=nvmetest,addr=0xb,serial=OGEN-VIRTUAL',
                 '-device', 'nvme-ns,bus=nvmetest,drive=nvmefixture,nsid=1']
    if 'pc-external-selftest' in recipe.features:
        for device in (system_device,'virtio-keyboard-pci,addr=0x7','virtio-tablet-pci,addr=0x8'):
            at=args.index(device)
            if args[at-1]!='-device':raise ValueError('Invalid reference device composition')
            del args[at-1:at+1]
        args+=['-device','qemu-xhci,id=xhci,addr=0xa,p2=4,p3=0',
               '-device','usb-storage,id=external0,drive=system0,bus=xhci.0,port=1',
               '-device','usb-hub,id=hub0,bus=xhci.0,port=2,ports=4',
               '-device','usb-kbd,id=keyboard0,bus=xhci.0,port=2.1',
               '-device','usb-mouse,id=pointer0,bus=xhci.0,port=2.2']
    if qmp:args+=['-qmp',str(qmp)]
    if not allow_reboot:args+=['-no-reboot']
    if os.environ.get('QEMU_DATA'):args+=['-L',os.environ['QEMU_DATA']]
    return args

def launch(recipe,*,kernel=None,graphics='auto',render_node=None,headless=False,acceleration='auto',frontend='auto'):
    if 'terminal-maintenance' in recipe.features:
        raise ValueError('Terminal maintenance requires a disposable QEMU volume')
    if graphics not in ('auto','ramfb','cpu','gop') or render_node:raise ValueError('This BSP qualifies CPU GOP only; native GPU acceleration unavailable')
    selected=select_acceleration(acceleration)
    prepared=prepare(recipe,kernel)
    host_display=pc_display.select(frontend,headless)
    print(f'PC UEFI / CPU GOP / frontend={host_display} / accelerator={selected} / signed disposable kernel / no physical installation',flush=True)
    if acceleration=='auto' and selected=='tcg':print('KVM inaccessible : émulation CPU TCG ; les performances ne sont pas celles du PC natif.',flush=True)
    try:return subprocess.call(command(recipe,prepared,disk(),headless=headless,allow_reboot=True,acceleration=selected,frontend=frontend if headless else host_display))
    except KeyboardInterrupt:return 0

"""Explicit virtual inference inputs; never inference readiness or disk discovery."""
import hashlib,json,os,stat
from .catalog import ROOT
def hashed(path,maximum,expected_size=None):
    fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    with os.fdopen(fd,'rb')as stream:
        before=os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or not 0<before.st_size<=maximum or (expected_size is not None and before.st_size!=expected_size):raise ValueError('Inference input type/size')
        digest=hashlib.sha256()
        while block:=stream.read(1024*1024):digest.update(block)
        after=os.fstat(stream.fileno())
        if (before.st_size,before.st_mtime_ns,before.st_ctime_ns)!=(after.st_size,after.st_mtime_ns,after.st_ctime_ns):raise ValueError('Inference input changed')
    return digest.hexdigest()
def capsule(variant='inference-preview'):
    if variant not in ('inference-preview','inference-2b-preview','inference-avx2-preview'):raise ValueError('Explicit inference capsule profile required')
    avx=variant=='inference-avx2-preview'
    path=ROOT/('target/native-inference/ogen-llama-capsule'+('-avx2'if avx else''))
    metadata=path.with_suffix('.json')
    if metadata.is_symlink() or metadata.stat().st_size>16384:raise ValueError('Inference capsule provenance')
    record=json.loads(metadata.read_text())
    if (record.get('engine',{}).get('commit')!='b1b770d90d94cad9e9ea5b993bdbc383a522fb28' or record.get('isa')!=('x86_64-avx2-fma'if avx else'x86_64-sse2') or record.get('threads')!=1
        or hashed(path,32*1024*1024,record.get('image_bytes'))!=record.get('image_sha256')
        or hashed(ROOT/'native/inference/worker.cpp',65536)!=record.get('worker_sha256')):raise ValueError('Inference capsule differs from locked source/build')
    return path
def model(variant='inference-preview'):
    if variant in ('inference-preview','inference-avx2-preview'):file,size,pin='Qwen3.5-0.8B-Q4_K_M.gguf',527502816,'f5b14da98939b60bbe1019a964eba656407e1e0b64f1fe3003ff6d650e93bfec'
    elif variant=='inference-2b-preview':file,size,pin='Qwen3.5-2B-Q4_K_M.gguf',1270808032,'0bfe35afc9f05b7fac3fa04925e051ac7939a42a8a17ea11afc99701bea826cc'
    else:raise ValueError('Explicit inference model profile required')
    path=ROOT/'target/native-inference/models'/file
    if hashed(path,1536*1024*1024,size)!=pin:raise ValueError('Inference model differs from selected asset')
    return path

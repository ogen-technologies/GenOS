#!/usr/bin/env python3
"""Only the pinned upstream public JFK PCM fixture, never a microphone."""
import hashlib,json,os,resource,selectors,struct,subprocess,time,wave
from lab import ROOT,CACHE,assets,checked,fingerprint,source

def main():
 entry=assets()['whisper-base-multilingual'];model=checked(CACHE/'models'/entry['file'],entry)
 tree=source('whisper-source');sample=tree/'samples/jfk.wav'
 with wave.open(str(sample),'rb')as stream:
  assert stream.getparams()[:3]==(1,2,16000)
  count=stream.getnframes();assert 0<count<=480000
  pcm=stream.readframes(count);assert len(pcm)==count*2
 binary=CACHE/'ogen-whisper-capsule-avx2';manifest=json.loads(binary.with_suffix('.json').read_text())
 assert fingerprint(binary)[1]==manifest['image_sha256']and fingerprint(ROOT/'native/inference/whisper.cpp')[1]==manifest['worker_sha256']
 before=resource.getrusage(resource.RUSAGE_CHILDREN);started=time.monotonic()
 process=subprocess.Popen([str(binary),str(model)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,env={'LANG':'C','LC_ALL':'C'},bufsize=0)
 output=bytearray();selector=selectors.DefaultSelector();selector.register(process.stdout,selectors.EVENT_READ)
 try:
  # Input is fixed public data; write incrementally with pipe backpressure.
  payload=struct.pack('<4I',0x5141474f,1,count,16000)+pcm
  descriptor=process.stdin.fileno();os.set_blocking(descriptor,False);at=0
  selector.register(process.stdin,selectors.EVENT_WRITE)
  while time.monotonic()-started<120:
   for key,_ in selector.select(.1):
    if key.fileobj is process.stdin:
     try:at+=os.write(descriptor,payload[at:at+65536])
     except BlockingIOError:continue
     if at==len(payload):selector.unregister(process.stdin);process.stdin.close()
    else:
     block=os.read(key.fd,16385);output.extend(block)
     if len(output)>16400:raise ValueError('Whisper output bound')
     if not block:selector.unregister(process.stdout)
   if process.poll()is not None and not selector.get_map():break
  else:raise ValueError('Whisper fixture deadline')
 finally:
  if process.poll()is None:
   process.terminate()
   try:process.wait(5)
   except subprocess.TimeoutExpired:process.kill();process.wait()
  selector.close()
 after=resource.getrusage(resource.RUSAGE_CHILDREN)
 assert process.returncode==0 and len(output)>=16
 magic,version,status,bytes_=struct.unpack('<4I',output[:16]);assert magic==0x5341474f and version==1 and status==0 and bytes_==len(output)-16
 text=bytes(output[16:]).decode();words=' '.join(__import__('re').findall('[a-z]+',text.lower()))
 valid='ask not what your country can do for you'in words and'ask what you can do for your country'in words
 report={'schema':1,'scope':'linux-host-public-asr-fixture','model_sha256':entry['sha256'],'image_sha256':manifest['image_sha256'],
         'engine_commit':manifest['engine']['commit'],'sample_sha256':hashlib.sha256(sample.read_bytes()).hexdigest(),
         'sample_seconds':count/16000,'public_fixture_transcript':text,'transcript_validated':valid,
         'wall_seconds':round(time.monotonic()-started,3),'cpu_seconds':round(after.ru_utime+after.ru_stime-before.ru_utime-before.ru_stime,3),
         'max_rss_kib':after.ru_maxrss,'native_ogen_admitted':False,'microphone_opened':False,'native_audio_driver_admitted':False}
 (ROOT/'artifacts/inference-whisper-host.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))
 assert valid,'Public transcript differs'

if __name__=='__main__':main()

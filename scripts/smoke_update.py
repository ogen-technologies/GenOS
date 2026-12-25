#!/usr/bin/env python3
"""Native QEMU HTTPS -> verified inactive image -> explicit consent -> A/B boot.

All keys, disks, TLS and metadata are disposable. No USB, personal system disk,
production service or hardware admission is used by this test.
"""
import http.server,json,os,shutil,ssl,subprocess,tempfile,threading,time
from pathlib import Path
from qemu_common import ROOT
from build_kernel import build
from smoke import Guest
from test_certificates import certificates
from update_fixture import prepare


def run():
    subprocess.run(['cargo','build','--locked','--offline','-p','gen-update-tool'],cwd=ROOT,check=True)
    tool=ROOT/'target/debug/gen-update-tool'
    def command(*args):return subprocess.check_output([str(tool),*map(str,args)],cwd=ROOT,text=True)
    report=ROOT/'artifacts/device-lab-refactor/update-qemu.json';report.parent.mkdir(parents=True,exist_ok=True)
    env_names=['GEN_OS_DISK','GEN_OS_NETWORK','GEN_OS_STORE_CA','GEN_OS_STORE_HOST','GEN_OS_STORE_IP','GEN_OS_STORE_PORT',
               'GEN_OS_UPDATE_ROOT','GEN_OS_UPDATE_INSTALLED','GEN_OS_UPDATE_PIN','GEN_OS_UPDATE_TEST_CONSENT']
    prior={key:os.environ.get(key) for key in env_names}
    for key in env_names:os.environ.pop(key,None)
    try:
        with tempfile.TemporaryDirectory(prefix='ogen-update-smoke-') as directory:
            folder=Path(directory);certificates(folder)
            candidate=build(2,['update-health-selftest'])
            pin=prepare(folder,candidate);image=Path(candidate)
            disk=folder/'slots.img';command('qemu-init',disk,image)
            ranges=[]
            class Handler(http.server.BaseHTTPRequestHandler):
                protocol_version='HTTP/1.1'
                def log_message(self,*_args):pass
                def do_GET(self):
                    if self.path=='/bundle.json':
                        payload=(folder/'bundle.json').read_bytes();self.send_response(200)
                        self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(payload)))
                        self.send_header('Connection','close');self.end_headers();self.wfile.write(payload);return
                    if self.path!='/image':self.send_error(404);return
                    total=image.stat().st_size;value=self.headers.get('Range','');parts=value.removeprefix('bytes=').split('-')
                    if len(parts)!=2 or not all(v.isdecimal() for v in parts):self.send_error(416);return
                    start,end=map(int,parts)
                    if not 0<=start<=end<total or end-start+1>4*1024**2:self.send_error(416);return
                    ranges.append(start);self.send_response(206);self.send_header('Content-Type','application/vnd.ogen.system-image')
                    self.send_header('Content-Length',str(end-start+1));self.send_header('Content-Range',f'bytes {start}-{end}/{total}')
                    self.send_header('Connection','close');self.end_headers()
                    with image.open('rb') as source:
                        source.seek(start)
                        remaining=end-start+1
                        while remaining:
                            data=source.read(min(65536,remaining));self.wfile.write(data);remaining-=len(data)
            server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
            tls=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);tls.minimum_version=ssl.TLSVersion.TLSv1_3;tls.set_ecdh_curve('prime256v1')
            tls.load_cert_chain(folder/'server.pem',folder/'server.key');server.socket=tls.wrap_socket(server.socket,server_side=True)
            owner=threading.Thread(target=server.serve_forever,daemon=True);owner.start()
            os.environ.update(GEN_OS_DISK=str(disk),GEN_OS_NETWORK='1',GEN_OS_STORE_CA=str(folder/'ca.der'),GEN_OS_STORE_HOST='store.ogen.test',
                GEN_OS_STORE_IP='10.0.2.2',GEN_OS_STORE_PORT=str(server.server_port),GEN_OS_UPDATE_ROOT=str(folder/'root.json'),
                GEN_OS_UPDATE_PIN=pin,GEN_OS_UPDATE_INSTALLED=str(folder/'installed.json'))
            try:
                # First pass downloads and verifies; the confirmed slot stays A.
                client=build(2,['update-selftest']);guest=Guest(client,'qemu-update-download')
                started=time.monotonic()
                try:
                    guest.wait('UPDATE_SELFTEST_RESULT ',timeout=((image.stat().st_size+4*1024**2-1)//(4*1024**2))*150)
                    assert b'Err(' not in guest.output,guest.output.decode(errors='replace')
                    guest.wait('Ok(())')
                finally:guest.close()
                downloaded=json.loads(command('qemu-status',disk));assert downloaded['confirmed']==1 and downloaded['pending'] is None
                assert json.loads(downloaded['journal'])['phase']=='downloaded'
                os.environ['GEN_OS_UPDATE_TEST_CONSENT']='disposable-qemu-fixture'
                client=build(2,['update-selftest']);guest=Guest(client,'qemu-update-consent')
                try:guest.wait('UPDATE_TRIAL_ARMED',timeout=150)
                finally:guest.close()
                assert json.loads(command('qemu-status',disk))['pending']==2
                assert ranges==list(range(0,image.stat().st_size,4*1024**2)), 'resume must not redownload the already verified full image'
                # Power loss after selection consumes the trial and falls back.
                interrupted=folder/'interrupted.img';shutil.copyfile(disk,interrupted)
                first=json.loads(command('qemu-select',interrupted,folder/'interrupted-first.elf'))
                fallback=json.loads(command('qemu-select',interrupted,folder/'interrupted-fallback.elf'))
                assert first['slot']=='b' and fallback['slot']=='a' and fallback['sequence']==1
                selected=folder/'selected.elf';selection=json.loads(command('qemu-select',disk,selected))
                assert selection['slot']=='b' and selection['sequence']==2
                shutil.copyfile(image.with_suffix('.json'),selected.with_suffix('.json'))
                guest=Guest(selected,'qemu-update-health')
                try:guest.wait('UPDATE_HEALTH_CONFIRMED 2',timeout=45)
                finally:guest.close()
                final=json.loads(command('qemu-status',disk));assert final['confirmed']==2 and final['pending'] is None
                report.write_text(json.dumps({'schema':1,'native_https':True,'signature_verification':'ML-DSA-65',
                    'download_without_activation':True,'resume_without_redownload':True,'independent_one_shot_selector':True,
                    'fallback_after_interruption':True,'guest_health_acknowledgement':True,'physical_devices_used':False,
                    'candidate_provenance':json.loads(image.with_suffix('.provenance.json').read_text()),
                    'downloader_provenance':json.loads(Path(client).with_suffix('.provenance.json').read_text()),
                    'image_bytes':image.stat().st_size,'range_bytes':4*1024**2,'request_offsets':ranges,
                    'elapsed_seconds':round(time.monotonic()-started,3)},indent=2)+'\n')
            finally:server.shutdown();server.server_close();owner.join(timeout=5)
    finally:
        for key,value in prior.items():
            if value is None:os.environ.pop(key,None)
            else:os.environ[key]=value
    print('PASS native signed OTA, separate consent, one-shot A/B fallback and QEMU health acknowledgement')


if __name__=='__main__':run()

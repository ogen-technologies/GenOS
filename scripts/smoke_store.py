#!/usr/bin/env python3
"""QEMU: guest catalogue over authenticated TLS, explicit publisher consent,
install a separate ARM64 ELF, then launch it. Uses a disposable local service."""
import argparse,hashlib,json,os,re,socket,subprocess,tempfile,time
from pathlib import Path
from qemu_common import ROOT,TARGET
from build_kernel import build
from display_profiles import resolve
from smoke import Guest,GuestUi,ARTIFACTS
from smoke_apps import PASSWORD,tool,unlock
from test_certificates import certificates

def run(gic, label=None):
    label=label or f"qemu-store-gic{gic}"
    report_path=ARTIFACTS/(label+".json")
    report_path.unlink(missing_ok=True)
    subprocess.run(["cargo","build","--locked","--offline","-p","gen-app-tool"],cwd=ROOT,check=True)
    subprocess.run(["cargo","build","--locked","--offline","--release","--target",TARGET,"--target-dir","target/user","-p","gen-user-counter"],cwd=ROOT,check=True)
    subprocess.run(["npm","run","store:build"],cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
    with tempfile.TemporaryDirectory(prefix="ogen-store-smoke-") as directory:
        folder=Path(directory);certificates(folder)
        (folder/"store.key").write_bytes(os.urandom(64));(folder/"store.key").chmod(0o600)
        tool("keygen",folder/"publisher.sealed",folder/"publisher.recovery")
        tool("pack",ROOT/"user/counter/manifest.json",ROOT/f"target/user/{TARGET}/release/gen-user-counter",folder/"publisher.sealed",folder/"publisher.recovery",folder/"counter.ogenapp")
        tool("provision",folder/"system.img",folder/"device.recovery",secret=PASSWORD)
        with socket.socket() as probe:probe.bind(("127.0.0.1",0));port=probe.getsockname()[1]
        with (folder/"server.log").open("w+") as log:
            fixture_env = os.environ.copy()
            # The fixture runs from the workspace root, not server/store.
            # Use the exact Rust validator built above; never skip validation.
            fixture_env["OGEN_CONTRACT_VALIDATOR"] = str(ROOT/"target/debug/gen-app-tool")
            server=subprocess.Popen(["node",str(ROOT/"server/store/dist/tests/transport-fixture.js"),directory,str(port)],cwd=ROOT,env=fixture_env,stdout=log,stderr=log)
            try:
                deadline=time.monotonic()+45
                while "TLS_FIXTURE_READY" not in (folder/"server.log").read_text():
                    if server.poll() is not None:raise RuntimeError((folder/"server.log").read_text())
                    if time.monotonic()>deadline:raise RuntimeError("TLS fixture did not start")
                    time.sleep(.1)
                os.environ.update(GEN_OS_STORE_CA=str(folder/"ca.der"),GEN_OS_STORE_HOST="store.ogen.test",GEN_OS_STORE_IP="10.0.2.2",GEN_OS_STORE_PORT=str(port),GEN_OS_DISK=str(folder/"system.img"),GEN_OS_NETWORK="1")
                kernel=build(gic,screen="480x800");guest=Guest(kernel,label,gic)
                kernel_digest=hashlib.sha256(kernel.read_bytes()).hexdigest()
                try:
                    unlock(guest)
                    ui=GuestUi(guest,resolve("480x800"))
                    guest.send("ui settings","UI: Settings");time.sleep(.4)
                    ui.setting("applications","UI: Setting(Applications)")
                    time.sleep(.4)
                    ui.setting("apps.store","Some(Store)")
                    guest.wait("STORE: catalogue verified transport / 1 entries",timeout=100);time.sleep(.4)
                    guest.click(220,300)
                    time.sleep(.4)
                    assert b"STORE: package ready for consent" not in guest.output, "opening public details downloaded a package"
                    guest.screenshot(label+"-details")
                    guest.click(308,704)
                    guest.wait("STORE: package ready for consent",timeout=150);time.sleep(.4)
                    guest.screenshot(label+"-review")
                    guest.click(172,704)
                    time.sleep(.4)
                    guest.click(308,704)
                    guest.wait("STORE: installed",timeout=50)
                    guest.wait("\n")
                    installed=re.findall(rb"STORE: installed ([^\r\n]+)",guest.output)
                    assert installed, "installed application identity was not published"
                    guest.send("ui home","UI: Home");time.sleep(.4)
                    ui.swipe((410,420),(70,420),"UI: Applications")
                    time.sleep(.4)
                    ui.launcher_application(installed[-1].decode(),"NATIVE_APP org.ogen.counter: Exit(0)")
                    guest.screenshot(label+"-installed")
                finally:guest.close()
            finally:
                server.terminate()
                try:server.wait(timeout=10)
                except subprocess.TimeoutExpired:server.kill();server.wait()
                for name in ["GEN_OS_STORE_CA","GEN_OS_STORE_HOST","GEN_OS_STORE_IP","GEN_OS_STORE_PORT","GEN_OS_DISK","GEN_OS_NETWORK"]:os.environ.pop(name,None)
    report_path.write_text(json.dumps({"schema":"ogen.store.consumer-smoke.v1","passed":True,"kernel_sha256":kernel_digest,"gic":gic,"public_details_without_download":True,"explicit_download":True,"verified_package_and_publisher_consent":True,"install_and_native_launch":True,"physical_hardware_used":False,"personal_vault_used":False,"public_ingress_tested":False},indent=2)+"\n")
    print(f"PASS GIC{gic}: public details, explicit download, TLS catalogue, signed package, separate approval/install, native ELF launch")

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument("--gic",type=int,choices=(2,3),default=2);parser.add_argument("--label",help="distinct artifact prefix, preserving previous binary-bound proofs");args=parser.parse_args()
    if args.label and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}",args.label):parser.error("--label must be a simple artifact name of at most 64 characters")
    ARTIFACTS.mkdir(exist_ok=True);run(args.gic,args.label)

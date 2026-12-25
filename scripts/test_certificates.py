"""Disposable local TLS certificates. Never reuse these as deployment keys."""
import subprocess
from pathlib import Path

def certificates(folder: Path, name="store.ogen.test"):
    def openssl(*args):
        subprocess.run(["openssl", *map(str,args)],cwd=folder,check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    openssl("req","-x509","-newkey","ec","-pkeyopt","ec_paramgen_curve:P-256","-nodes","-keyout","ca.key","-out","ca.pem","-subj","/CN=Disposable Ogen Test CA","-days","3650","-addext","basicConstraints=critical,CA:TRUE","-addext","keyUsage=critical,keyCertSign,cRLSign")
    openssl("req","-new","-newkey","ec","-pkeyopt","ec_paramgen_curve:P-256","-nodes","-keyout","server.key","-out","server.csr","-subj",f"/CN={name}")
    (folder/"extensions.cnf").write_text(f"basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:{name}\n")
    openssl("x509","-req","-in","server.csr","-CA","ca.pem","-CAkey","ca.key","-CAcreateserial","-out","server.pem","-days","3650","-extfile","extensions.cnf")
    openssl("x509","-in","ca.pem","-outform","DER","-out","ca.der")
    openssl("x509","-in","server.pem","-outform","DER","-out","server.der")
    for name in ["ca.key","server.key"]:(folder/name).chmod(0o600)

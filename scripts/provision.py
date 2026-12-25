#!/usr/bin/env python3
"""Provision an encrypted OS image with hidden local password input."""
import argparse
import getpass
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("disk")
parser.add_argument("recovery", help="offline recovery file, created with mode 0600")
parser.add_argument("--recover",action="store_true",help="recover an existing image using its offline code and a new password; stop QEMU first")
args = parser.parse_args()
secret = getpass.getpass("Phrase secrète locale (12 caractères minimum) : ")
if secret != getpass.getpass("Confirmer : "):
    raise SystemExit("Les phrases ne correspondent pas.")
subprocess.run(["cargo", "run", "--locked", "--offline", "-p", "gen-app-tool", "--", "recover" if args.recover else "provision", args.disk, args.recovery], input=secret.encode(), check=True)
del secret
print("Récupération terminée." if args.recover else "Disque créé. Conservez le fichier de récupération hors de cet appareil.")

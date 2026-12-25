#!/usr/bin/env python3
"""Check the public sources and export a reviewed Git tree without its history."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import posixpath
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]
SPDX = "GPL-3.0-only"
GPL_SHA256 = "3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986"
PREFIX = "ogen-os/"
ARCHIVE = "ogen-os-source.tar.gz"
REQUIRED = {
    "LICENSE", "README.md", "CONTRIBUTING.md", "SECURITY.md", "THIRD_PARTY_NOTICES.md",
    "docs/installation.md", "docs/portage-assiste.md", "docs/publication.md",
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "ogen-qemu", "scripts/env.sh",
    "scripts/check_qemu_host.py", ".gitattributes", ".gitignore", ".github/workflows/ci.yml",
}
PRIVATE_DIRS = {
    ".git", ".tools", ".aws", ".ssh", ".codex", ".agents", ".private", ".venv", "target", "node_modules",
    "__pycache__", ".pytest_cache",
}
PRIVATE_SUFFIXES = (
    ".img", ".qcow2", ".bundle", ".raw", ".iso", ".pem", ".key", ".p12", ".pfx", ".jks",
    ".keystore", ".gguf", ".token", ".recovery", ".sqlite", ".sqlite3", ".log", ".pyc",
)
# Never include a matched value in diagnostics, even in a public CI log.
SENSITIVE = (
    (rb"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----", "clé privée"),
    (rb"\b(?:gh[pousr]_[A-Za-z0-9]{35,}|github_pat_[A-Za-z0-9_]{40,}|npm_[A-Za-z0-9]{32,}|"
     rb"(?:AKIA|ASIA)[A-Z0-9]{16})\b", "jeton"),
    (rb"(?im)^\s*(?://[^\s]+:)?_auth(?:Token)?\s*=\s*[A-Za-z0-9+/_.-]{8,}", "authentification npm"),
    (rb"(?i)\b(?:https?|mongodb(?:\+srv)?|postgres(?:ql)?|redis)://[^\s/:@{}]+:[^\s/@{}$]+@", "URL avec identifiants"),
    (rb"/(?:home|Users)/[A-Za-z0-9_.-]+/(?:Desktop|Downloads|Documents|Videos|Pictures|\.ssh|\.cargo)/", "chemin personnel"),
)
PATTERNS = [(re.compile(pattern), label) for pattern, label in SENSITIVE]


def git(*args, root=ROOT):
    return subprocess.check_output(["git", *args], cwd=root)


def validate_path(name):
    path = PurePosixPath(name)
    if (path.is_absolute() or not path.name or str(path) != name or ".." in path.parts
            or "\\" in name or not name.isprintable()):
        raise ValueError("chemin non portable dans les sources")
    if (path.parts[0] in {"state", "artifacts"}
            or PRIVATE_DIRS.intersection(path.parts)
            or name.startswith("devices/mt6763-tablet/reference/crelander-t40/assets/")
            or name.startswith(("server/cloud/dist/", "server/store/dist/"))
            or path.name in {".npmrc", ".netrc", "id_rsa", "id_ed25519", ".env"}
            or (path.name.startswith(".env.") and path.name != ".env.example")
            or name.lower().endswith(PRIVATE_SUFFIXES)):
        raise ValueError(f"{name} · fichier privé ou généré")


def check_content(name, data):
    # This negative unit test deliberately rejects a URL containing userinfo.
    if name == "crates/telephony/tests/carrier.rs":
        data = data.replace(b'"http://' b'u:p@host/x"', b'""')
    for pattern, label in PATTERNS:
        if pattern.search(data):
            raise ValueError(f"{name} · présence possible de {label}")
    if name == "LICENSE" and hashlib.sha256(data).hexdigest() != GPL_SHA256:
        raise ValueError("LICENSE · vérifier le texte intégral de la GPL v3")
    if name.startswith("vendor/"):
        return
    if PurePosixPath(name).name == "Cargo.toml":
        manifest = tomllib.loads(data.decode())
        if name == "Cargo.toml":
            found = manifest["workspace"]["package"].get("license")
        else:
            found = manifest["package"].get("license")
            if found == {"workspace": True} and "workspace" not in manifest:
                return
        if found != SPDX:
            raise ValueError(f"{name} · licence Cargo attendue {SPDX}")
    if name in {"package.json", "server/cloud/package.json", "server/store/package.json",
                "server/cloud/package-lock.json", "server/store/package-lock.json"}:
        manifest = json.loads(data)
        if name.endswith("package-lock.json"):
            manifest = manifest["packages"][""]
        if manifest.get("license") != SPDX:
            raise ValueError(f"{name} · licence npm attendue {SPDX}")


def check_links(name, data, paths):
    markdown = re.sub(r"```.*?```", "", data.decode(), flags=re.S)
    for link in re.findall(r"\[[^\]\n]*\]\(([^\s)]+)\)", markdown):
        relative = unquote(link.partition("#")[0])
        if not relative or re.match(r"[a-zA-Z][a-zA-Z0-9+.-]*:", relative):
            continue
        target = posixpath.normpath(posixpath.join(posixpath.dirname(name), relative))
        if target != "." and target not in paths:
            raise ValueError(f"{name} · lien absent des sources exportées vers {target}")


def check_tree(root):
    if not (root / ".git").exists():
        raise ValueError("exécuter le contrôle dans un dépôt Git à sa racine")
    listed = git("ls-files", "-z", "--cached", "--others", "--exclude-standard", root=root)
    names = {path for path in listed.decode().split("\0") if path}
    missing = REQUIRED - names
    if missing:
        raise ValueError(f"fichiers absents : {', '.join(sorted(missing))}")
    paths = names | {str(parent) for name in names for parent in PurePosixPath(name).parents}
    fingerprints = {}
    for name in sorted(names):
        validate_path(name)
        path = root / name
        if path.is_symlink() or not path.is_file() or path.resolve() != path:
            raise ValueError(f"{name} · un fichier ordinaire est requis")
        data = path.read_bytes()
        check_content(name, data)
        if name.endswith(".md") and not name.startswith("vendor/"):
            check_links(name, data, paths)
        fingerprints[name] = hashlib.sha256(data).digest()
    if not (root / "ogen-qemu").stat().st_mode & 0o111:
        raise ValueError("ogen-qemu · permission d’exécution manquante")
    return fingerprints


def verify_archive(path, fingerprints):
    remaining = dict(fingerprints)
    with tarfile.open(path, "r:gz") as archive:
        for member in archive:
            if member.isdir() and member.name == PREFIX.rstrip("/"):
                continue
            if not member.name.startswith(PREFIX):
                raise ValueError("répertoire racine inattendu dans l’archive")
            name = member.name[len(PREFIX):]
            validate_path(name)
            if member.isdir():
                continue
            if not member.isfile() or name not in remaining:
                raise ValueError(f"{name} · entrée supplémentaire, lien ou doublon")
            if name == "ogen-qemu" and not member.mode & 0o111:
                raise ValueError("ogen-qemu non exécutable dans l’archive")
            with archive.extractfile(member) as stream:
                if hashlib.file_digest(stream, "sha256").digest() != remaining.pop(name):
                    raise ValueError(f"{name} · octets modifiés lors de l’export")
    if remaining:
        raise ValueError(f"fichier absent de l’archive : {min(remaining)}")


def export(root, fingerprints):
    if git("status", "--porcelain", "--untracked-files=normal", root=root):
        raise ValueError("export réservé à une révision Git propre, vérifier git status")
    # Use the tree object, so the tar header does not carry a private commit ID.
    tree = git("rev-parse", "HEAD^{tree}", root=root).decode().strip()
    timestamp = git("show", "-s", "--format=%ct", "HEAD", root=root).decode().strip()
    output = root / "artifacts" / "public"
    if output.resolve() != output:
        raise ValueError("répertoire de publication redirigé")
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        path = Path(temp) / ARCHIVE
        git("archive", "--format=tar.gz", f"--prefix={PREFIX}", f"--mtime=@{timestamp}",
            f"--output={path}", tree, root=root)
        verify_archive(path, fingerprints)
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksum = Path(temp) / (ARCHIVE + ".sha256")
        checksum.write_text(f"{digest}  {ARCHIVE}\n")
        for item in (path, checksum):
            item.replace(output / item.name)
    return output / ARCHIVE


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", action="store_true", help="also export the clean committed tree")
    args = parser.parse_args()
    files = check_tree(ROOT)
    print(f"Sources publiques · {len(files)} fichiers contrôlés")
    if args.archive:
        print(export(ROOT, files))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, tarfile.TarError) as error:
        sys.exit(f"Contrôle de publication refusé · {error}")

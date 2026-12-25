#!/usr/bin/env python3
"""Package a previously validated AAR. Does not publish or assert unexecuted tests."""
import argparse
import gzip
import hashlib
import io
import json
import pathlib
import shutil
import subprocess
import tarfile
import tomllib
import zipfile
from datetime import datetime, timezone

ANDROID = pathlib.Path(__file__).resolve().parents[1]
RUST = ANDROID.parent
ROOT = RUST.parent

def run(*args, cwd=RUST):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()

def digest(raw):
    return hashlib.sha3_512(raw).hexdigest()

def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + '\n')

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=pathlib.Path)
    args = parser.parse_args()
    version = tomllib.loads((RUST / 'Cargo.toml').read_text())['package']['version']
    output = (args.output or ANDROID / 'release' / version).resolve()
    output.mkdir(parents=True, exist_ok=True)
    artifact_name = f'gen-cypher-android-{version}'
    aar = ANDROID / 'library/build/outputs/aar/library-release.aar'
    pom = ANDROID / 'library/build/publications/release/pom-default.xml'
    sources_jar = ANDROID / 'library/build/intermediates/source_jar/release/release-sources.jar'
    for source, name in [(aar, artifact_name + '.aar'), (pom, artifact_name + '.pom'),
                         (sources_jar, artifact_name + '-sources.jar')]:
        shutil.copyfile(source, output / name)
    with zipfile.ZipFile(aar) as archive:
        libraries = [name for name in archive.namelist() if name.endswith('.so')]
        expected = {f'jni/{abi}/libgen_cypher_android_v3.so' for abi in ['arm64-v8a', 'armeabi-v7a', 'x86_64', 'x86']}
        if set(libraries) != expected:
            raise SystemExit('AAR does not contain exactly the four expected native libraries')
        native_hashes = {name: digest(archive.read(name)) for name in sorted(libraries)}
    for name in ['README.md', 'PQ_API.md', 'QUIET_INTEGRATION.md', 'SECURITY.md', 'VALIDATION.md', 'library/consumer-rules.pro',
                 'gradle/verification-metadata.xml', 'buildscript-gradle.lockfile', 'library/gradle.lockfile',
                 'tests/bc-1.85.2.lock.json']:
        destination = output / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ANDROID / name, destination)
    shutil.copyfile(RUST / 'Cargo.lock', output / 'Cargo.lock')
    shutil.copyfile(RUST / 'tests/vectors/nist/PROVENANCE.json', output / 'NIST-PROVENANCE.json')

    # The snapshot contains source and tests, never target/, build/, generated release/ or .git/.
    paths = run('git', 'ls-files', '--cached', '--others', '--exclude-standard', cwd=ROOT).splitlines()
    root_sources = {'package.json', 'package-lock.json', 'tsconfig.json',
                    'rollup.config.cjs.js', 'rollup.config.esm.js', 'rollup.config.types.js', 'VERSIONING.md',
                    'README.md', 'README_FR.md', 'generate-types.sh', 'generate-mjs.sh',
                    'obfuscator.config.json'}
    paths = sorted({p for p in paths if (p.startswith(('rust/', 'src/', '__test__/', 'scripts/')) or p in root_sources)
                    and (ROOT / p).is_file()})
    source_hashes = {p: digest((ROOT / p).read_bytes()) for p in paths}
    write_json(output / 'source-manifest.json', source_hashes)
    with (output / (artifact_name + '-source.tar.gz')).open('wb') as raw_archive:
        with gzip.GzipFile(filename='', mode='wb', fileobj=raw_archive, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode='w') as archive:
                for path in paths:
                    raw = (ROOT / path).read_bytes()
                    entry = tarfile.TarInfo(path)
                    entry.size = len(raw)
                    entry.mode = 0o755 if (ROOT / path).stat().st_mode & 0o111 else 0o644
                    archive.addfile(entry, io.BytesIO(raw))

    # Resolve exactly the Android native package and its normal/build graph, without legacy API.
    metadata = json.loads(run('cargo', 'metadata', '--manifest-path', str(ANDROID / 'native/Cargo.toml'),
        '--format-version', '1', '--no-default-features', '--locked', '--offline', '--filter-platform', 'aarch64-linux-android'))
    packages = {p['id']: p for p in metadata['packages']}
    nodes = {n['id']: n for n in metadata['resolve']['nodes']}
    root = next(p['id'] for p in packages.values() if p['name'] == 'gen-cypher-android-v3')
    selected = set()
    def visit(pid):
        if pid in selected:
            return
        selected.add(pid)
        for dep in nodes[pid]['deps']:
            if any(kind['kind'] != 'dev' for kind in dep['dep_kinds']):
                visit(dep['pkg'])
    visit(root)
    lock = tomllib.loads((RUST / 'Cargo.lock').read_text())
    checksums = {(p['name'], p['version']): p.get('checksum') for p in lock['package']}
    components = []
    refs = {pid: f"pkg:cargo/{packages[pid]['name']}@{packages[pid]['version']}" for pid in selected}
    dependencies = []
    for pid in sorted(selected):
        p = packages[pid]
        component = {'type': 'library', 'bom-ref': refs[pid], 'name': p['name'], 'version': p['version'],
                     'purl': refs[pid], 'properties': [{'name': 'gen-cypher:cargo-features', 'value': ','.join(nodes[pid]['features'])}]}
        checksum = checksums.get((p['name'], p['version']))
        if checksum:
            component['hashes'] = [{'alg': 'SHA-256', 'content': checksum}]
        if p.get('license'):
            component['licenses'] = [{'expression': p['license']}]
        components.append(component)
        dependencies.append({'ref': refs[pid], 'dependsOn': sorted({refs[d['pkg']] for d in nodes[pid]['deps']
            if d['pkg'] in selected and any(k['kind'] != 'dev' for k in d['dep_kinds'])})})
    kotlin_ref = 'pkg:maven/org.jetbrains.kotlin/kotlin-stdlib@2.2.10'
    annotations_ref = 'pkg:maven/org.jetbrains/annotations@13.0'
    components += [
        {'type': 'library', 'bom-ref': kotlin_ref, 'group': 'org.jetbrains.kotlin', 'name': 'kotlin-stdlib', 'version': '2.2.10', 'purl': kotlin_ref, 'licenses': [{'license': {'id': 'Apache-2.0'}}]},
        {'type': 'library', 'bom-ref': annotations_ref, 'group': 'org.jetbrains', 'name': 'annotations', 'version': '13.0', 'purl': annotations_ref, 'licenses': [{'license': {'id': 'Apache-2.0'}}]},
    ]
    dependencies += [{'ref': kotlin_ref, 'dependsOn': [annotations_ref]}, {'ref': annotations_ref, 'dependsOn': []}]
    aar_ref = f'pkg:maven/com.ogentechnologies/gen-cypher-android@{version}'
    dependencies.append({'ref': aar_ref, 'dependsOn': [refs[root], kotlin_ref]})
    sbom = {'bomFormat': 'CycloneDX', 'specVersion': '1.6', 'version': 1,
            'metadata': {'component': {'type': 'library', 'bom-ref': aar_ref, 'name': 'gen-cypher-android', 'version': version, 'purl': aar_ref,
                'hashes': [{'alg': 'SHA3-512', 'content': digest(aar.read_bytes())}]}},
            'components': components, 'dependencies': dependencies}
    write_json(output / 'sbom.cdx.json', sbom)
    write_json(output / 'native-sha3-512.json', native_hashes)
    predicate = {
        'created': datetime.now(timezone.utc).isoformat(), 'builder': 'local unsigned build',
        'gitBaseCommit': run('git', 'rev-parse', 'HEAD', cwd=ROOT),
        'gitDirty': bool(run('git', 'status', '--porcelain', cwd=ROOT)),
        'sourceManifestSha3_512': digest((output / 'source-manifest.json').read_bytes()),
        'toolchain': {'rustc': run('rustc', '--version'), 'cargo': run('cargo', '--version'),
            'rustToolchainFile': (RUST / 'rust-toolchain.toml').read_text(),
            'gradle': '9.5.1', 'agp': '9.3.2', 'ndk': '29.0.14206865', 'minSdk': 24, 'compileSdk': 37},
        'cargoLockSha3_512': digest((RUST / 'Cargo.lock').read_bytes()),
        'gradleVerificationSha3_512': digest((ANDROID / 'gradle/verification-metadata.xml').read_bytes()),
        'nativeLibraries': native_hashes,
        'testReport': {'path': 'VALIDATION.md', 'sha3_512': digest((output / 'VALIDATION.md').read_bytes())},
        'reproduce': 'See README.md and scripts/test-pq-interop.sh; buildRustAndroid uses cargo --locked and verified Gradle dependencies.',
    }
    statement = {'_type': 'https://in-toto.io/Statement/v1',
        'subject': [{'name': artifact_name + '.aar', 'digest': {'sha3_512': digest(aar.read_bytes())}}],
        'predicateType': 'https://ogentechnologies.com/gen-cypher/local-build/v1', 'predicate': predicate}
    write_json(output / 'provenance.json', statement)
    (output / 'SHA3-512SUMS').write_text(''.join(f'{digest(p.read_bytes())}  {p.relative_to(output)}\n'
        for p in sorted(output.rglob('*')) if p.is_file() and p.name != 'SHA3-512SUMS'))
    print(output)
    print('AAR SHA3-512:', digest(aar.read_bytes()))

if __name__ == '__main__':
    main()

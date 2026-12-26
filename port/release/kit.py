"""Build a reproducible source kit. Read Git blobs, never the local ramdisk or ROM."""
import hashlib
import io
import re
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXED = set("""
LICENSE README.md Cargo.toml Cargo.lock rust-toolchain.toml
resources/fonts/KirkMono-OFL.txt
crates/skyward-pack/src/mtp.rc crates/skyward-pack/src/task_profiles.json
port/README.md port/devices/tb371fc.toml port/diag/build.sh port/diag/policy.sh
port/618-boot-profile.json port/charger-v7.sha256
port/patches/tb371fc/0021-power-supply-qcom-pm8150b-fix-qc-5v5-and-hvdcp-opts-mask.patch
port/init/init-stage0.sh port/init/init.rc port/init/prepare-vendor.sh
port/init/prop.default port/init/reboot port/init/skyward-usb.rc port/init/skyward-hal.rc
port/scripts/build-base-ramdisk.py port/sepolicy/skyward-recovery.cil
port/tests/check-image.py port/tests/check-init.py
port/release/assemble.sh port/release/README.md
""".split())
RUST = re.compile(r'crates/skyward(?:-[a-z0-9-]+)?/(?:Cargo\.toml|build\.rs|(?:examples|src)/(?:[\w-]+/)*[\w-]+\.rs|locales/[\w-]+\.toml)')


def git(*args):
    return subprocess.check_output(['git', *args], cwd=ROOT)


def pack(rev):
    entries = {}
    for record in git('ls-tree', '-rz', rev).split(b'\0'):
        if not record:
            continue
        meta, name = record.split(b'\t', 1)
        path = name.decode()
        if path not in FIXED and not RUST.fullmatch(path):
            continue
        mode, kind, oid = meta.decode().split()
        if mode not in ('100644', '100755') or kind != 'blob':
            raise ValueError('not a regular source file: ' + path)
        entries[path] = oid
    if FIXED - entries.keys():
        raise ValueError('missing inputs: ' + str(sorted(FIXED - entries.keys())))
    blobs = subprocess.check_output(['git', 'cat-file', '--batch'], cwd=ROOT,
                                    input=('\n'.join(entries.values())+'\n').encode())
    stream = io.BytesIO(blobs)
    files = {}
    for name, oid in entries.items():
        got, kind, size = stream.readline().decode().split()
        if got != oid or kind != 'blob' or int(size) > 2**21:
            raise ValueError('unexpected object: ' + name)
        contents = stream.read(int(size))
        if stream.read(1) != b'\n' or b'\0' in contents or b'-----BEGIN PRIVATE KEY' in contents:
            raise ValueError('not public source: ' + name)
        contents.decode('utf-8')
        files[name] = contents
    files['REVISION'] = (rev+'\n').encode()
    files['SHA256SUMS'] = ''.join(f'{hashlib.sha256(v).hexdigest()}  {k}\n' for k,v in files.items()).encode()
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w') as z:
        for name, data in files.items():
            info = zipfile.ZipInfo(name)
            info.create_system = 3
            info.external_attr = (0o100755 if name.endswith('.sh') else 0o100644) << 16
            z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return buf.getvalue()


if __name__ == '__main__':
    commit = git('rev-parse', 'HEAD').decode().strip()
    kit = pack(commit)
    version = re.search(rb'^version = "([0-9.]+)"', git('show', commit+':Cargo.toml'), re.M)[1].decode()
    # Must never match the on-device updater's skyward-v...-tb371fc-*.zip pattern.
    out = ROOT / 'out' / ('tb371fc-local-builder-v'+version+'-'+commit[:10]+'.zip')
    out.parent.mkdir(exist_ok=True)
    out.write_bytes(kit)
    print(hashlib.sha256(kit).hexdigest(), out.name)

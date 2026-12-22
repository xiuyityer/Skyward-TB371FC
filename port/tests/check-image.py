"""Check an assembled TB371FC recovery before flashing or packaging."""
import argparse
import gzip
import hashlib
from pathlib import Path
import struct

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("image", type=Path)
parser.add_argument("--diagnostic", action="store_true", help="permit the local recovery-only policy")
args = parser.parse_args()


def require(ok, reason):
    if not ok:
        raise SystemExit(reason)


data = args.image.read_bytes()
require(len(data) == 104857600 and data[:8] == b'ANDROID!' and data[-64:-60] == b'AVBf', 'bad image or footer')
page, version = struct.unpack_from('<II', data, 36)
require((page, version) == (4096, 2), 'wrong boot layout')
cmd = data[64:576] + data[608:1632]
require(b'androidboot.slot_suffix=_a' in cmd and b'androidboot.hardware=tb371fc' in cmd, 'wrong target')
require(b'permissive' not in cmd and b'selinux=0' not in cmd and b'enforcing=0' not in cmd, 'insecure command line')
kernel, _, size = struct.unpack_from('<III', data, 8)
offset = page + ((kernel + page - 1) // page) * page
ramdisk = gzip.decompress(data[offset:offset + size])
files = {}
i = 0
while True:
    require(ramdisk[i:i+6] == b'070701', 'bad newc entry')
    fields = [int(ramdisk[i+n:i+n+8], 16) for n in range(6, 110, 8)]
    name = ramdisk[i+110:i+109+fields[11]].decode().removeprefix('./')
    i = (i + 110 + fields[11] + 3) & ~3
    if name == 'TRAILER!!!':
        break
    require(name not in files and i + fields[6] <= len(ramdisk), 'duplicate or truncated entry')
    files[name] = ramdisk[i:i+fields[6]]
    i = (i + fields[6] + 3) & ~3

require(files['skyward/init-stage0.sh'] == (root/'init/init-stage0.sh').read_bytes(), 'unexpected stage0')
require(files['sepolicy'] == (root/'out/skyward-recovery.sepolicy').read_bytes(), 'unexpected policy')
props = files['prop.default'].decode().splitlines()
for key, value in [('ro.secure','1'), ('ro.adb.secure','1'), ('ro.debuggable','0'),
                   ('ro.ota.allow_downgrade','false'), ('persist.sys.usb.config','none')]:
    require([s for s in props if s.startswith(key+'=')] == [key+'='+value], 'unsafe or missing '+key)
require(b'https://api.github.com/repos/xiuyityer/Skyward-TB371FC/releases/latest' in files['system/bin/recovery'], 'wrong channel')
if not args.diagnostic:
    import subprocess
    # Recompile from the checked policy sources so stale diagnostic binaries cannot pass.
    import os
    result = subprocess.run(['bash', str(root/'diag/policy.sh')], env=dict(os.environ, DIAGNOSTIC='0'))
    require(result.returncode == 0, 'release policy check failed')
    require(files['sepolicy'] == (root/'out/skyward-recovery.sepolicy').read_bytes(), 'policy mismatch')
print('diagnostic' if args.diagnostic else 'image checks passed', hashlib.sha256(data).hexdigest())

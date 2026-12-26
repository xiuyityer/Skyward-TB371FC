"""Check an assembled TB371FC recovery before flashing or packaging."""
import argparse
import gzip
import hashlib
import json
import re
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
profile = json.loads((root/'618-boot-profile.json').read_text())
require(hashlib.sha256(data[page:page+kernel]).hexdigest() == profile['kernel_sha256'],
        'unexpected TB371FC kernel for the PM8150B module')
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

# Check the actual merged ramdisk, including the list consumed by stage-0.
pins = {path: digest for digest, path in
        (line.split() for line in (root/'charger-v7.sha256').read_text().splitlines())}
pmic = 'lib/modules/pm8150b/'
charger = 'qcom_pm8150b_charger.ko'
require(hashlib.sha256(files.get(pmic+charger, b'')).hexdigest() == pins['inputs/qcom_pm8150b_charger_v25.ko'],
        'missing or incorrect PM8150B v7 charger')
load = files.get(pmic+'modules.load', b'')
require(load.endswith(b'\n') and load.split(b'\n').count(charger.encode()) == 1,
        'stage-0 must load the PM8150B charger exactly once')
require(files.get(pmic+'tb371fc_smb1396_pps.ko'), 'missing SMB1396 PPS module')

# Context files and compiled policy must originate from the same ROM.
require(files['system/etc/init/hw/init.rc'] == (root/'init/init.rc').read_bytes(), 'unexpected init actions')
hal = (root/'init/skyward-hal.rc').read_bytes()
require(files['system/etc/init/skyward-hal.rc'] == hal, 'unexpected HAL definitions')
names = re.findall(rb'^service (sky-[a-z]+) ', hal, re.M)
controls = [line for line in files['system/etc/selinux/plat_property_contexts'].splitlines()
            if b'skyward_service_start_prop' in line]
expected_controls = []
for name in names:
    expected_controls.append(b'ctl.start$' + name + b' u:object_r:skyward_service_start_prop:s0 exact string')
    expected_controls.append(b'ctl.stop$' + name + b' u:object_r:skyward_service_start_prop:s0 exact string')
require(controls == expected_controls, 'unexpected HAL control properties')
inputs = ["plat_sepolicy", "system_ext_sepolicy", "product_sepolicy", "plat_pub_versioned",
          "30.0", "30.0.compat", "vendor_sepolicy"]
sources = [root/'c17-cil'/(name+'.cil') for name in inputs] + [root/'sepolicy/skyward-recovery.cil']
types = set()
for source in sources:
    types.update(re.findall(rb'^\s*\(type\s+(\w+)\)', source.read_bytes(), re.M))
for name, content in files.items():
    if name.endswith('_contexts'):
        missing = set(re.findall(rb'u:object_r:(\w+):', content)) - types
        require(not missing, f'{name}: undeclared SELinux labels {sorted(missing)}')

require(b"--root_seclabel" not in files["system/etc/init/adbd.rc"], "adbd root label override")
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

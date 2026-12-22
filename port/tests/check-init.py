"""Check TB371FC-specific invariants before packaging the recovery."""
import re
from pathlib import Path

root = Path(__file__).resolve().parents[1]
for path in (root / 'init').glob('init*.rc'):
    for block in re.split(r'(?=^(?:on|service) )', path.read_text(), flags=re.M):
        if block.startswith('service ') and not re.search(r'^\s+user root\s*$', block, re.M):
            raise SystemExit(f'{path}: missing user root in {block.splitlines()[0]}')

config = (root / 'devices/tb371fc.toml').read_text()
modules = re.search(r'^\[modules\]\n(.*?)(?=^\[|\Z)', config, re.M | re.S)
# Upstream source_dir resolves vendor_boot to /lib/modules even on boot v2.
if not modules or not re.search(r'^sources\s*=\s*\["vendor_boot"\]\s*$', modules[1], re.M):
    raise SystemExit('Expected the stage-0 ramdisk module source vendor_boot')

# The packer injects its MTP mount in the fs event. Prepare the gadget first.
usb = (root / 'init/skyward-usb.rc').read_text()
early = re.search(r'^on early-fs\n(.*?)(?=^on |\Z)', usb, re.M | re.S)
if not early or 'mkdir /config/usb_gadget/g1 ' not in early[1] or 'mkdir /dev/usb-ffs ' not in early[1]:
    raise SystemExit('USB gadget and FunctionFS parent must exist before fs')
main = (root / 'init/init.rc').read_text()
if not re.search(r'^on fs\n(?:[ \t].*\n)*?    start servicemanager$', main, re.M):
    raise SystemExit('Start servicemanager before recovery queries VINTF')
if re.search(r'^    setprop sys\.usb\.config ', main, re.M):
    raise SystemExit('Leave USB function selection to Skyward settings')

# Keep the ColorOS vendor property labels registered without granting init mac_admin.
policy = (root / 'sepolicy/skyward-recovery.cil').read_text()
for family in ('market', 'display', 'perf'):
    t = f'vendor_c17_{family}_prop'
    if f'(type {t})' not in policy or f'(roletype object_r {t})' not in policy:
        raise SystemExit(f'missing ColorOS property label {t}')
if '--root_seclabel' in (root / 'scripts/build-base-ramdisk.py').read_text():
    raise SystemExit('do not request a root ADB label')
if 'diag/observe.sh' in (root / 'diag/build.sh').read_text():
    raise SystemExit('the standard image must not inject a USB console')

# The recovery client may ask init to start only these installed executables.
hal = (root / 'init/skyward-hal.rc').read_text()
client = (root.parent / 'crates/skyward/src/services.rs').read_text()
wlan_client = (root.parent / 'crates/skyward/src/wlan.rs').read_text()
services = re.findall(r'^service (sky-[a-z]+) (\S+)(?: .*)?$', hal, re.M)
mapping = re.findall(r'"(/[^"]+)" => Some\("(sky-[a-z]+)"\)', client)
if 'sky-wpa' in wlan_client and '/vendor/bin/hw/wpa_supplicant' in wlan_client:
    mapping.append(('/vendor/bin/hw/wpa_supplicant', 'sky-wpa'))
if len(services) != 7 or sorted(services) != sorted((name, path) for path, name in mapping):
    raise SystemExit("HAL declarations must match the seven client paths")
if hal.count('    disabled\n') != len(services) or re.search(r'^\s*(?:seclabel|on|capabilities)\b', hal, re.M):
    raise SystemExit("HALs require explicit start and executable-based transitions")

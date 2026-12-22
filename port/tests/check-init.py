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

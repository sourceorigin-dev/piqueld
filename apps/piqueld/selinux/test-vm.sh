#!/bin/bash
# Boots a disposable, enforcing Fedora guest with a read-only release directory.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/release"
cp apps/site/install.sh apps/piqueld/selinux/test.sh target/dist/*.tar.gz target/dist/SHA256SUMS "$work/release"
cd "$work"
image=Fedora-Cloud-Base-Generic-45-1.4.x86_64.qcow2
curl -fsSL --retry 3 "https://download.fedoraproject.org/pub/fedora/linux/releases/45/Cloud/x86_64/images/$image" -o "$image"
echo "50bdc5e70f6a24f540932d15411c1c6ae9fcfa40fb990d876d83c5cc823b2ad0  $image" | sha256sum -c -
echo 'instance-id: piqueld-policy-test' >meta-data
cat >user-data <<'DATA'
#cloud-config
runcmd:
  - mkdir /mnt/release
  - mount -t 9p -o trans=virtio,version=9p2000.L,ro release /mnt/release
  - bash /mnt/release/test.sh >/root/test.log 2>&1
  - poweroff
DATA
genisoimage -quiet -rock -joliet -V cidata -o seed.iso user-data meta-data
status=0
timeout 15m qemu-system-x86_64 -accel kvm -cpu host -smp 2 -m 2800 \
    -drive "file=$image,format=qcow2,if=virtio" -cdrom seed.iso \
    -nic user,model=virtio-net-pci -display none -serial file:console -no-reboot \
    -virtfs local,path=release,mount_tag=release,security_model=none,readonly=on || status=$?
if (( status != 0 )); then
    if [[ -f console ]]; then tail -20 console; fi
    exit "$status"
fi
grep -F 'piqueld SELinux checks passed' console || {
    grep -B 10 -F 'SELinux test failed' console || tail -20 console
    exit 1
}

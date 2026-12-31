#!/bin/bash
# Runs only inside the disposable Fedora VM, with the release mounted read-only.
set -Eeuo pipefail
export PATH=/usr/local/bin:/usr/sbin:/usr/bin
export SYSTEMD_PAGER=cat
export HOME=/root
trap 'echo "SELinux test failed on line $LINENO: $BASH_COMMAND" >/dev/ttyS0' ERR
test "$(getenforce)" = Enforcing
dnf -qy install moby-engine container-selinux libselinux-utils git openssh-clients >/dev/ttyS0 2>&1
systemctl start docker
cd /mnt/release
set -- piqueld-*-x86_64-linux.tar.gz
archive=$1
version=${archive#piqueld-}
version=${version%-x86_64-linux.tar.gz}
builds=/usr/local/lib/piqueld
override=/etc/systemd/system/piqueld.service.d/selinux.conf
install_release() {
    env -u HOME PIQUELD_VERSION="$version" PIQUELD_RELEASE_URL=file:///mnt/release sh install.sh --yes >/root/install.log 2>&1
}
verify_service() {
    test "$(readlink "$builds/current")" = "$1"
    test "$(getenforce)" = Enforcing
    matchpathcon -V "$(readlink -f "$builds/current/piqueld")"
    local pid
    pid=$(systemctl show piqueld -p MainPID --value)
    grep -q ':piqueld_t:' "/proc/$pid/attr/current"
    selinux_check_access system_u:system_r:container_t:s0 system_u:system_r:piqueld_t:s0 unix_stream_socket connectto
    piquelctl --socket /run/piqueld/piqueld.sock status >/dev/null
}
install_release
test ! -e "$override"
test -s "$builds/current/piqueld.pp"
if piqueld doctor >/root/check.log 2>&1; then false; fi
grep -q piqueld_exec_t /root/check.log
piqueld doctor --fix --yes
install_release
verify_service "$version"
matchpathcon -V /var/lib/piqueld/ingress/control
mkdir /root/next
cp "$archive" "/root/next/piqueld-$version-next-x86_64-linux.tar.gz"
(cd /root/next && sha256sum -- *.tar.gz >SHA256SUMS)
sed -i 's/^# Policy SHA256 .*/# Policy SHA256 changed/' "$override"
if piqueld update --version "$version-next" --from /root/next >/root/refusal.log 2>&1; then false; fi
grep -q 'the SELinux policy or systemd override has changed' /root/refusal.log
verify_service "$version"
cp "$builds/current/selinux.conf" "$override"
cp /etc/piqueld/config.toml /root/original
echo 127.0.0.1 dashboard.example.test >>/etc/hosts
cat >>/etc/piqueld/config.toml <<'CONF'
allowed_hosts = ["dashboard.example.test"]
[auth]
public_url = "https://dashboard.example.test"
CONF
piqueld update --version "$version-next" --from /root/next
verify_service "$version-next"
grep -q 'Public URL' /var/lib/piqueld/update.json
grep -q 'piquelctl doctor' /var/lib/piqueld/update.json
if piqueld doctor >/root/degraded.log 2>&1; then false; fi
grep -q 'dashboard.example.test' /root/degraded.log
echo "degraded dashboard detected without rollback" >/dev/ttyS0
cp /root/original /etc/piqueld/config.toml
piqueld update rollback
verify_service "$version"
piqueld doctor
piqueld doctor --remove --yes
test ! -e "$override"
semodule -l >/root/modules
if grep -qw piqueld /root/modules; then false; fi
matchpathcon -V "$(readlink -f "$builds/current/piqueld")"
test "$(getenforce)" = Enforcing
echo 'piqueld SELinux checks passed' >/dev/ttyS0

#!/bin/sh
# Runs the folder place's tests on a CIFS mount (SMB 3.0) of a local Samba share, and the test
# of one folder used through its local path and through the mount at once. Needs a privileged
# Linux container (mount) with network access for the packages. Invented account and password.
# Usage (from the workspace root): sh scripts/cifs-test.sh
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >/dev/null
apt-get install -y -qq samba cifs-utils >/dev/null
share=/srv/smriti-share
mount_point=/mnt/smriti-cifs
mkdir -p "$share" "$mount_point"
chmod 0777 "$share"
id smrititest >/dev/null 2>&1 || useradd -M smrititest
printf 'invented-pass-77\ninvented-pass-77\n' | smbpasswd -a -s smrititest >/dev/null
cat >/etc/samba/smb.conf <<CONF
[global]
  server min protocol = SMB3_00
  map to guest = never
  smb ports = 445
[share]
  path = $share
  read only = no
  valid users = smrititest
  force user = root
CONF
smbd -D
sleep 2
mount -t cifs //127.0.0.1/share "$mount_point" \
  -o vers=3.0,username=smrititest,password=invented-pass-77,uid=0,gid=0
trap 'umount "$mount_point" 2>/dev/null || true; pkill smbd || true' EXIT
grep " $mount_point " /proc/mounts
mkdir -p "$share/contract"
SMRITI_TEST_ROOT="$mount_point/contract" cargo test -p smriti-store --test folder_contract -- --nocapture 2>&1 \
  | grep -E '^test |test result|panicked|clone outcome|probe:' || true
SMRITI_CIFS_LOCAL="$share" SMRITI_CIFS_MOUNT="$mount_point" \
  cargo test -p smriti-store --test cifs_semantics -- --nocapture --test-threads=1 2>&1 \
  | grep -E 'CIFS|^test |test result|panicked' || true

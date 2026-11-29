#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
#
# The XNU guest's root disk: an HFS+ volume (a raw image, hdiutil's UDRW
# format: the volume from offset 0) holding this Mac's own macOS user space
# (dyld and its shared cache, launchd, /bin, /sbin and /usr) and the
# configuration in kernel/tools/xnu-root/: a console getty for launchd, a
# default administrator (XNU_USER, default "mac") with passwordless sudo,
# and password checks off (there is no opendirectoryd). Runs on macOS
# (hdiutil); the result is for this machine only: Apple's binaries are not
# redistributable.
#
# usage: xnu-rootfs.sh OUT.img [SIZE]   (SIZE for hdiutil, default 10g)
set -eu

out=$1
size=${2:-10g}
user=${XNU_USER:-mac}
here=$(cd "$(dirname "$0")" && pwd)
cfg=$here/xnu-root
mnt=$(mktemp -d)
man=$(mktemp)
trap 'hdiutil detach -quiet "$mnt" 2>/dev/null || true; rmdir "$mnt" 2>/dev/null || true; rm -f "$man"' EXIT

rm -f "$out" "$out.dmg"
hdiutil create -quiet -size "$size" -fs HFS+ -volname Macintosh -layout NONE "$out.dmg"
mv "$out.dmg" "$out"
hdiutil attach -quiet -nobrowse -noverify -mountpoint "$mnt" "$out"

dsc=/System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld
mkdir -p "$mnt$dsc" "$mnt/usr" "$mnt/dev" "$mnt/private/tmp" "$mnt/private/etc" \
	"$mnt/private/var/tmp" "$mnt/private/var/run" "$mnt/private/var/db" \
	"$mnt/private/var/log/com.apple.xpc.launchd" "$mnt/private/var/root" "$mnt/System/Library/CoreServices" \
	"$mnt/Library/LaunchDaemons" "$mnt/Library/Preferences" "$mnt/Users/$user" \
	"$mnt/Applications" "$mnt/Volumes"
ln -s private/tmp "$mnt/tmp"
ln -s private/var "$mnt/var"
ln -s private/etc "$mnt/etc"
ln -s "$dsc" "$mnt/System/Library/dyld"

# dyld's arm64e shared cache: all of macOS's libraries live there.
for f in "$dsc"/dyld_shared_cache_arm64e*; do
	cp "$f" "$mnt$dsc/"
done

# The programs, as they are on this Mac. cp keeps no owner and drops the
# setuid bits: the manifest (hfs-chown.py) puts back what is not root's or
# has a set-id bit.
for d in bin sbin usr/bin usr/sbin usr/libexec usr/lib usr/share; do
	cp -RPp "/$d" "$mnt/usr/../$d" 2>/dev/null || true
done
# The few programs only root can read (sudo, visudo): from a copy root
# made readable (XNU_PRIV, `kernel/xnu.sh priv` says how); the manifest
# below gives them their modes back.
priv=${XNU_PRIV:-$here/../../vendor/build/xnu/priv}
for f in usr/bin/sudo usr/sbin/visudo; do
	if [ -r "$priv/$f" ]; then
		cp "$priv/$f" "$mnt/$f"
	else
		echo "xnu-rootfs: no /$f (kernel/xnu.sh priv)" >&2
	fi
done
mkdir -p "$mnt/private/var/db/sudo"
cp /System/Library/CoreServices/SystemVersion.plist "$mnt/System/Library/CoreServices/"
# The time zone database (tzinit's boot task), UTC by default.
mkdir -p "$mnt/private/var/db"
cp -RP /private/var/db/timezone "$mnt/private/var/db/" 2>/dev/null || true
ln -sf /var/db/timezone/zoneinfo/UTC "$mnt/private/etc/localtime"
# File system bundles (mount finds mount_hfs in hfs.fs).
cp -RP /System/Library/Filesystems "$mnt/System/Library/" 2>/dev/null || true
mkdir -p "$mnt/Library/Filesystems"
ln -s /System/Library/Filesystems/hfs.fs "$mnt/Library/Filesystems/hfs.fs"
python3 -I - "$man" /bin /sbin /usr/bin /usr/sbin /usr/libexec /usr/lib /usr/share /System/Library/Filesystems /private/var/db/timezone <<'PY'
import os, stat, sys
out = open(sys.argv[1], "w")
for top in sys.argv[2:]:
    for root, dirs, files in os.walk(top):
        for name in dirs + files:
            p = os.path.join(root, name)
            try:
                st = os.lstat(p)
            except OSError:
                continue
            if stat.S_ISLNK(st.st_mode):
                continue
            if st.st_uid != 0 or st.st_gid != 0 or st.st_mode & 0o6000:
                out.write(f"{p} {st.st_uid} {st.st_gid} {st.st_mode & 0o7777:o}\n")
PY

# /etc: this Mac's generic files, then kernel/tools/xnu-root/etc over them.
for f in gettytab shells profile zprofile zshrc bashrc paths protocols services \
	hosts networks rpc csh.cshrc csh.login csh.logout man.conf manpaths; do
	[ -e "/private/etc/$f" ] && cp -p "/private/etc/$f" "$mnt/private/etc/" || true
done
cp -Rp /private/etc/pam.d /private/etc/paths.d /private/etc/manpaths.d "$mnt/private/etc/" 2>/dev/null || true
chmod -R u+w "$mnt/private/etc"
cp -Rp "$cfg/etc/." "$mnt/private/etc/"
sed "s/@USER@/$user/g" "$cfg/passwd.in" > "$mnt/private/etc/passwd"
sed "s/@USER@/$user/g" "$cfg/master.passwd.in" > "$mnt/private/etc/master.passwd"
sed "s/@USER@/$user/g" "$cfg/group.in" > "$mnt/private/etc/group"
sed "s/@USER@/$user/g" "$cfg/sudoers.d/unkernel.in" > "$mnt/private/etc/sudoers.d/unkernel"
mkdir -p "$mnt/System/Library/xpc" "$mnt/System/Library/LaunchDaemons"
# The jobs' plists on disk too, where the cache says they are (launchd
# checks them).
cp "$cfg/LaunchDaemons/"*.plist "$mnt/System/Library/LaunchDaemons/"
for l in $(grep -v '^#' "$cfg/daemons"); do
	cp "/System/Library/LaunchDaemons/$l.plist" "$mnt/System/Library/LaunchDaemons/" 2>/dev/null || true
done
# shellcheck disable=SC2046
python3 -I "$here/xnu-launchd-plist.py" "$mnt/System/Library/xpc/launchd.plist" \
	"$cfg/LaunchDaemons/"*.plist -- $(grep -v '^#' "$cfg/daemons")
# Boot tasks that need what the guest has not: fsck (the root is mounted
# as it is) and BootCacheControl (the BootCache kext; launchd's boot waits
# on its "tag" forever).
rm -f "$mnt/sbin/fsck" "$mnt/usr/sbin/BootCacheControl"
cp -p "$cfg/sbin/fsck" "$mnt/sbin/fsck"
cp -p "$cfg/sbin/fsck" "$mnt/usr/sbin/BootCacheControl"

# The brew and port tools (no packages): Homebrew's repository as the
# installer lays it out, and MacPorts' base.
if [ -d /opt/homebrew/.git ]; then
	mkdir -p "$mnt/opt"
	git clone -q --depth 1 "file:///opt/homebrew" "$mnt/opt/homebrew"
	git -C "$mnt/opt/homebrew" remote set-url origin https://github.com/Homebrew/brew
fi
# Homebrew stays the default user's (brew refuses to run as root).
python3 -I - "$mnt" "$man" <<'PY'
import os, stat, sys
mnt, man = sys.argv[1], sys.argv[2]
with open(man, "a") as out:
    for root, dirs, files in os.walk(mnt + "/opt/homebrew"):
        for name in [""] + dirs + files:
            p = os.path.join(root, name) if name else root
            st = os.lstat(p)
            if not stat.S_ISLNK(st.st_mode):
                out.write(f"{p[len(mnt):]} 501 80 {st.st_mode & 0o7777:o}\n")
PY
if [ -x /opt/local/bin/port ]; then
	mkdir -p "$mnt/opt/local/bin" "$mnt/opt/local/libexec" "$mnt/opt/local/share" "$mnt/opt/local/etc"
	cp -p /opt/local/bin/port /opt/local/bin/portindex /opt/local/bin/portmirror "$mnt/opt/local/bin/" 2>/dev/null || true
	cp -Rp /opt/local/libexec/macports "$mnt/opt/local/libexec/" 2>/dev/null || true
	cp -Rp /opt/local/share/macports "$mnt/opt/local/share/" 2>/dev/null || true
	cp -Rp /opt/local/etc/macports "$mnt/opt/local/etc/" 2>/dev/null || true
fi

cat >> "$man" <<EOF
/private/tmp 0 0 1777
/private/var/tmp 0 0 1777
/private/var/root 0 0 750
/Users/$user 501 20 755
/private/etc/master.passwd 0 0 600
/private/etc/sudoers.d/unkernel 0 0 440
/private/etc/sudoers 0 0 440
/private/var/db/sudo 0 0 700
EOF

sync
hdiutil detach -quiet "$mnt"

# Owned by root, as on macOS (hdiutil's volume gives every file to us).
python3 -I "$here/hfs-chown.py" "$out" "$(id -u)" "$man"
echo "$out: $(du -h "$out" | cut -f1)"

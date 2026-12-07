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
# usage: xnu-rootfs.sh OUT.img [SIZE] [hfs|apfs]   (SIZE for hdiutil, default 10g)
#
# hfs (the default) is a run of this user's: owners and set-id bits go in
# afterwards with hfs-chown.py. apfs must run as root (sudo): APFS has no
# offline editing, and only root can make files root's. The container holds
# the system volume Macintosh and a Preboot volume with a copy of the
# cryptex path's directories (PID 1's ignition would mount it over
# /System/Volumes/Preboot);
# OUT.img.uuid gets the system volume's UUID, for rd=uuid boot-uuid=. The
# default size holds this Mac's user space with about 2 GB to spare.
set -eu

out=$1
size=${2:-10g}
fs=${3:-hfs}
user=${XNU_USER:-mac}
here=$(cd "$(dirname "$0")" && pwd)
cfg=$here/xnu-root
mnt=$(mktemp -d)
pmnt=$(mktemp -d)
man=$(mktemp)
cdev=
cleanup() {
	if [ -n "$cdev" ]; then
		diskutil unmount force "$pmnt" >/dev/null 2>&1 || true
		diskutil unmount force "$mnt" >/dev/null 2>&1 || true
		hdiutil detach -quiet "$cdev" 2>/dev/null || true
	else
		hdiutil detach -quiet "$mnt" 2>/dev/null || true
	fi
	rmdir "$mnt" "$pmnt" 2>/dev/null || true
	rm -f "$man"
}
trap cleanup EXIT

say() {
	printf 'xnu-rootfs: %s\n' "$*" >&2
}

rm -f "$out" "$out.dmg" "$out.uuid"
say "$out: $fs, $size"
case $fs in
hfs)
	hdiutil create -quiet -size "$size" -fs HFS+ -volname Macintosh -layout NONE "$out.dmg"
	mv "$out.dmg" "$out"
	hdiutil attach -quiet -nobrowse -noverify -mountpoint "$mnt" "$out"
	;;
apfs)
	if [ "$(id -u)" != 0 ]; then
		echo "xnu-rootfs: apfs needs root (sudo): the files must be root's" >&2
		exit 2
	fi
	hdiutil create -quiet -size "$size" -fs APFS -volname Macintosh -layout NONE "$out.dmg"
	mv "$out.dmg" "$out"
	# The container (diskN) and its first volume (diskNs1), nothing mounted.
	cdev=$(hdiutil attach -nobrowse -noverify -nomount "$out" | awk '/EF57347C/{print $1}')
	[ -n "$cdev" ] || { echo "xnu-rootfs: no APFS container in $out" >&2; exit 1; }
	diskutil quiet apfs addVolume "$cdev" APFS Preboot -role B -nomount
	diskutil quiet mount -mountPoint "$mnt" "${cdev}s1"
	diskutil quiet mount -mountPoint "$pmnt" "${cdev}s2"
	# An image's volumes ignore ownership by default: every file would be
	# uid 99 on disk, and XNU maps a dyld cache only when root owns it.
	diskutil quiet enableOwnership "$mnt"
	diskutil quiet enableOwnership "$pmnt"
	diskutil info "${cdev}s1" | awk '/Volume UUID/{print $3}' > "$out.uuid"
	;;
*)
	echo "usage: $0 OUT.img [SIZE] [hfs|apfs]" >&2
	exit 2
	;;
esac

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
say "the dyld shared cache ($(du -sch "$dsc"/dyld_shared_cache_arm64e* | tail -1 | cut -f1))"
for f in "$dsc"/dyld_shared_cache_arm64e*; do
	cp "$f" "$mnt$dsc/"
done
# On APFS the Preboot volume gets the cryptex path's directories only: PID
# 1's ignition would mount it over /System/Volumes/Preboot, and does not
# get that far; the cache is 1.6 GB.
if [ "$fs" = apfs ]; then
	mkdir -p "$pmnt${dsc#/System/Volumes/Preboot}"
fi

# The programs, as they are on this Mac. cp keeps no owner and drops the
# setuid bits: the manifest (hfs-chown.py) puts back what is not root's or
# has a set-id bit.
for d in bin sbin usr/bin usr/sbin usr/libexec usr/lib usr/share; do
	say "/$d"
	cp -RPp "/$d" "$mnt/usr/../$d" 2>/dev/null || true
done
cp -RPp /System/Library/Perl "$mnt/System/Library/"
say "Atuin, zoxide and eza"
"$here/../../guest/tools/install-dev-tools.sh" "$mnt" darwin
"$here/../../guest/tools/install-shell-tools.sh" "$mnt" darwin
say "Rex server"
"$here/../../guest/tools/install-rex.sh" "$mnt" darwin-arm64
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
say "the file system bundles, the time zone database, /etc"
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
mkdir -p "$mnt/private/etc/sudoers.d"
sed "s/@USER@/$user/g" "$cfg/sudoers.d/unkernel.in" > "$mnt/private/etc/sudoers.d/unkernel"
mkdir -p "$mnt/System/Library/xpc" "$mnt/System/Library/LaunchDaemons"
# The jobs' plists on disk too, where the cache says they are (launchd
# checks them).
cp "$cfg/LaunchDaemons/"*.plist "$mnt/System/Library/LaunchDaemons/"
# The network job's script (en0 at the host stack's fixed addresses).
cp -p "$cfg/libexec/kw-network" "$mnt/usr/libexec/kw-network"
xcrun clang -arch arm64 -mmacosx-version-min=15 -O2 -Wall -Werror \
    "$here/../../guest/src/kwforward.c" -o "$mnt/usr/libexec/kwforward"
# configd's plugins, and its network preferences: one manual service on
# en0 at the host stack's addresses, which IPConfiguration applies and
# IPMonitor publishes (the DNS configuration libinfo and mDNSResponder
# resolve with). Without them configd runs DHCP on en0 and takes the
# address away.
# Only the plugins the network needs: the built-in ones (their bundles hold
# an Info.plist, the code is configd's) and IPConfiguration. Not the Wi-Fi,
# USB, PPP and sharing ones, nor PrinterNotifications, which crashes
# configd here (dispatch_async on a NULL queue after its libcups calls).
mkdir -p "$mnt/System/Library/SystemConfiguration"
for b in InterfaceNamer IPConfiguration IPMonitor KernelEventMonitor LinkConfiguration PreferencesMonitor QoSMarking; do
	cp -Rp "/System/Library/SystemConfiguration/$b.bundle" "$mnt/System/Library/SystemConfiguration/" 2>/dev/null || true
done
# securityd (for mDNSResponder's keychain callback) aborts without the
# Security framework's bundle on disk: its code is in the shared cache,
# its plug-ins, resources and XPC services are here (7 MB).
mkdir -p "$mnt/System/Library/Frameworks"
cp -Rp /System/Library/Frameworks/Security.framework "$mnt/System/Library/Frameworks/"
# securityd creates the system MDS databases from the framework's resources.
mkdir -p "$mnt/private/var/db/mds/system" "$mnt/private/var/db/mds/messages"
mkdir -p "$mnt/Library/Preferences/SystemConfiguration"
cp "$cfg/Library/Preferences/SystemConfiguration/preferences.plist" "$mnt/Library/Preferences/SystemConfiguration/"
# shellcheck disable=SC2046
python3 -I "$here/xnu-launchd-plist.py" "$mnt/System/Library/xpc/launchd.plist" \
	"$cfg/LaunchDaemons/"*.plist -- $(grep -v '^#' "$cfg/daemons")
# Boot tasks that need what the guest has not: fsck (the root is mounted
# as it is), BootCacheControl (the BootCache kext; launchd's boot waits
# on its "tag" forever) and apfs_boot_util (the mount phases want a
# System, Data and VM volume group; the root here is one flat volume).
abu=System/Library/Filesystems/apfs.fs/Contents/Resources/apfs_boot_util
rm -f "$mnt/sbin/fsck" "$mnt/usr/sbin/BootCacheControl" "$mnt/$abu"
cp -p "$cfg/sbin/fsck" "$mnt/sbin/fsck"
cp -p "$cfg/sbin/fsck" "$mnt/usr/sbin/BootCacheControl"
cp -p "$cfg/sbin/fsck" "$mnt/$abu"

# The brew and port tools (no packages): Homebrew's repository as the
# installer lays it out, and MacPorts' base.
say "brew and port"
if [ -d /opt/homebrew/.git ]; then
	mkdir -p "$mnt/opt"
	# (safe.directory: under sudo, git distrusts a directory root owns.)
	git -c safe.directory='*' clone -q --depth 1 "file:///opt/homebrew" "$mnt/opt/homebrew"
	git -c safe.directory='*' -C "$mnt/opt/homebrew" remote set-url origin https://github.com/Homebrew/brew
fi
"$here/../../guest/tools/install-console-tools.sh" "$mnt" darwin /private/var/root "/Users/$user"
"$here/../../guest/tools/darwin-console-tools.sh" "$mnt"
cat >> "$mnt/private/etc/zshrc" <<'ZSHRC'

if [[ -o interactive ]]; then
    command -v eza >/dev/null 2>&1 && alias ls='eza -l'
    eval "$(/usr/local/bin/atuin init zsh)"
    eval "$(/usr/local/bin/zoxide init zsh)"
fi
ZSHRC
# neofetch, from this Mac's Homebrew (brew install neofetch: a script in its
# Cellar and the bin link), run when an interactive zsh starts (/etc/zshrc).
if [ -d /opt/homebrew/Cellar/neofetch ] && [ -d "$mnt/opt/homebrew" ]; then
	mkdir -p "$mnt/opt/homebrew/Cellar" "$mnt/opt/homebrew/bin"
	cp -Rp /opt/homebrew/Cellar/neofetch "$mnt/opt/homebrew/Cellar/"
	cp -RP /opt/homebrew/bin/neofetch "$mnt/opt/homebrew/bin/"
	cat >> "$mnt/private/etc/zshrc" <<'ZSHRC'

# neofetch at the start of an interactive shell (kernel/tools/xnu-rootfs.sh).
if [[ -o interactive ]] && [ -x /opt/homebrew/bin/neofetch ]; then
	/opt/homebrew/bin/neofetch
fi
ZSHRC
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

if [ "$fs" = apfs ]; then
	# Copied by root: owners and set-id bits are the host's already; the
	# manifest's lines that are not root's, and the modes, by hand.
	say "owners and modes"
	chown -R 0:0 "$mnt/private/etc" "$mnt/System" "$mnt/Library" "$mnt/Applications" "$mnt/Volumes" "$mnt/sbin" 2>/dev/null || true
	while read -r path uid gid mode; do
		case $path in ""|\#*) continue ;; esac
		[ -e "$mnt$path" ] || continue
		chown -h "$uid:$gid" "$mnt$path"
		[ -L "$mnt$path" ] || chmod "$mode" "$mnt$path"
	done < "$man"
	chown -R 0:0 "$pmnt" 2>/dev/null || true
	sync
	diskutil quiet unmount "$pmnt"
	diskutil quiet unmount "$mnt"
	hdiutil detach -quiet "$cdev"
	cdev=
	echo "$out: $(du -h "$out" | cut -f1), system volume $(cat "$out.uuid")"
	exit 0
fi

say "owners and modes"
sync
hdiutil detach -quiet "$mnt"

# Owned by root, as on macOS (hdiutil's volume gives every file to us).
python3 -I "$here/hfs-chown.py" "$out" "$(id -u)" "$man"
echo "$out: $(du -h "$out" | cut -f1)"

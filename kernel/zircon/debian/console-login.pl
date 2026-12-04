#!/usr/bin/perl
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
use strict;
use warnings;

# F25 Starnix opens a placeholder NETLINK_AUDIT socket which cannot accept
# records. Tell libaudit that this protocol is unavailable. Syslog and the
# sudoers authorization and password checks still use their regular paths.
# Install from the initial privileged console process (arm64 Linux ABI).
my @filter = (
    [0x20, 0, 0, 0],  [0x15, 0, 5, 198],  # __NR_socket
    [0x20, 0, 0, 16], [0x15, 0, 3, 16],   # AF_NETLINK
    [0x20, 0, 0, 32], [0x15, 0, 1, 9],    # NETLINK_AUDIT
    [6, 0, 0, 0x50000 | 93],              # SECCOMP_RET_ERRNO | EPROTONOSUPPORT
    [6, 0, 0, 0x7fff0000],                # SECCOMP_RET_ALLOW
);
my $instructions = join '', map { pack 'SCCL', @$_ } @filter;
my $program = pack('Sx6', scalar @filter) . pack('P', $instructions);
syscall(277, 1, 0, $program) == 0 or die "seccomp: $!";
# The writable home mount lasts across logouts for this boot.
for my $name (qw(debian operator)) {
    my ($uid, $gid, $home) = (getpwnam($name))[2, 3, 7];
    next if -d $home;
    for my $dir ($home, "$home/.cache", "$home/.config", "$home/.config/neofetch") {
        mkdir $dir, 0700 or die "mkdir $dir: $!";
        chown $uid, $gid, $dir or die "chown $dir: $!";
    }
    my $path = "$home/.config/neofetch/config.conf";
    open my $config, '>', $path or die "open $path: $!";
    print $config 'get_cpu() { cpu="kwemu AArch64 ($(nproc))"; }', "\n";
    close $config or die "close $path: $!";
    chown $uid, $gid, $path or die "chown $path: $!";
}
$ENV{TERM} = 'xterm-256color';
my @args = mkdir('/run/console-started', 0700) ? ('-f', 'debian') : ();
exec '/usr/lib/busybox', 'login', @args or die "login: $!";

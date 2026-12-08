#!/usr/bin/perl
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
use strict;
use warnings;
use Socket qw(AF_INET AF_UNIX SOCK_STREAM inet_aton sockaddr_in sockaddr_un SHUT_WR);

sub copy_stream {
    my ($from, $to) = @_;
    while (1) {
        my $n = sysread($from, my $bytes, 16384);
        next if !defined($n) && $!{EINTR};
        last unless $n;
        my $off = 0;
        while ($off < $n) {
            my $sent = syswrite($to, $bytes, $n - $off, $off);
            next if !defined($sent) && $!{EINTR};
            return unless $sent;
            $off += $sent;
        }
    }
    shutdown($to, SHUT_WR);
}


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
    for my $file (qw(.tmux.conf .tmux.conf.local)) {
        symlink "/usr/local/share/oh-my-tmux/$file", "$home/$file" or die "symlink $file: $!";
    }
    my $path = "$home/.config/neofetch/config.conf";
    open my $config, '>', $path or die "open $path: $!";
    print $config 'get_cpu() { cpu="kwemu AArch64 ($(nproc))"; }', "\n";
    close $config or die "close $path: $!";
    chown $uid, $gid, $path or die "chown $path: $!";
}
$ENV{TERM} = 'xterm-256color';
my $first = mkdir('/run/console-started', 0700);
my $child;
if ($first && defined($child = fork()) && !$child) {
    # Controller.VsockConnect supplies a private stream for each host request.
    # Requests select a guest loopback TCP port, Rex operation or monitor sample.
    open STDIN, '<', '/dev/null' or die $!;
    open STDOUT, '>', '/dev/null' or die $!;
    open STDERR, '>', '/dev/null' or die $!;
    socket(my $listener, 40, 1, 0) or die "vsock: $!";
    bind($listener, pack('SSLLx4', 40, 0, 1022, 0xffffffff)) or die "bind: $!";
    listen($listener, 16) or die "listen: $!";
    my ($uid, $gid, $home) = (getpwnam('debian'))[2, 3, 7];
    defined($uid) && $uid != 0 or die "missing Debian user";
    use POSIX ();
    $) = "$gid $gid";
    POSIX::setgid($gid) == 0 && POSIX::setuid($uid) == 0 or die $!;
    chdir $home or die $!;
    @ENV{qw(HOME USER LOGNAME SHELL PATH)} =
        ($home, 'debian', 'debian', '/bin/bash', '/usr/local/bin:/usr/bin:/bin');
    my $socket = "$home/.local/state/rex/run/server.sock";
    my $status = "$home/.cache/rex-vsock-status";
    # Starting Rex once at boot keeps concurrent desktop probes from starting
    # competing daemons. Cache its own discovery response for this socket.
    my $warm = fork();
    if (defined($warm) && !$warm) {
        umask 0077;
        my $server = fork();
        if (defined($server) && !$server) {
            exec '/usr/local/bin/rex', 'server', 'run';
            exit 127;
        }
        for (1..180) {
            last if -S $socket;
            sleep 1;
        }
        my $inode = (stat $socket)[1];
        if ($inode && open(my $out, '>', "$status.$$")) {
            print $out "$inode\n";
            if (open(my $rex, '-|', '/usr/local/bin/rex', '--timeout', '120s', 'server', 'status', '--json')) {
                while (<$rex>) { print $out $_ }
                my $ok = close $rex;
                close $out;
                rename "$status.$$", $status if $ok;
            }
            unlink "$status.$$";
        }
        exit 0;
    }
    $SIG{CHLD} = 'IGNORE';
    while (1) {
        # F25 does not provide a peer sockaddr for a controller-backed socket.
        my $fd = syscall(242, fileno($listener), 0, 0, 0);  # arm64 accept4
        next if $fd < 0 && $!{EINTR};
        last if $fd < 0;
        open my $peer, '+<&=', $fd or die $!;
        my $pid = fork();
        if (defined($pid) && !$pid) {
            close $listener;
            $SIG{CHLD} = 'DEFAULT';
            my $request = '';
            while (length($request) < 18) {
                sysread($peer, $request, 18 - length($request), length($request)) or exit 1;
            }
            my $ack = pack('CCv v x8 V', 1, 0, 14, 1, 0xffffffff);
            if (substr($request, 0, 17) eq pack('CCv v x8 Cv', 1, 0, 15, 1, 0x86, 2)) {
                sysread($peer, $request, 1, 18) == 1 or exit 1;
                my $port = unpack('v', substr($request, 17));
                $port or exit 1;
                socket(my $tcp, AF_INET, SOCK_STREAM, 0) or exit 1;
                connect($tcp, sockaddr_in($port, inet_aton('127.0.0.1'))) or exit 1;
                my $connected = pack('CCv v V V V', 1, 0, 14, 1, 2, 0, 0xffffffff);
                syswrite($peer, $connected) == length($connected) or exit 1;
                my $sender = fork();
                defined $sender or exit 1;
                if (!$sender) {
                    copy_stream($peer, $tcp);
                    exit 0;
                }
                copy_stream($tcp, $peer);
                waitpid($sender, 0);
                exit 0;
            }
            if ($request eq pack('CCv v x8 CvC', 1, 0, 14, 1, 0x8c, 1, 0)) {
                syswrite($peer, $ack) == length($ack) or exit 1;
                open STDOUT, '>&', $peer or exit 1;
                close $peer;
                pipe(my $r, my $w) or exit 1;
                syswrite($w, "sample\n") == 7 or exit 1;
                close $w;
                open STDIN, '<&', $r or exit 1;
                exec '/bin/sh', '/usr/lib/unkernel-monitor.sh';
                exit 127;
            }
            my $op = unpack('C', substr($request, 17));
            exit 1 unless $op <= 1 &&
                $request eq pack('CCv v x8 CvC', 1, 0, 14, 1, 0x8b, 1, $op);
            syswrite($peer, $ack) == length($ack) or exit 1;
            if (!$op && open(my $cached, '<', $status)) {
                my $inode = <$cached>;
                chomp $inode if defined $inode;
                if ($inode && $inode == ((stat $socket)[1] // -1)) {
                    open STDOUT, '>&', $peer or exit 1;
                    print while <$cached>;
                    exit 0;
                }
            }
            if ($op) {
                # Forward to the same Debian user's Rex socket. Launching a
                # second emulated Rex CLI per WebSocket exceeds desktop timeouts.
                socket(my $rex, AF_UNIX, SOCK_STREAM, 0) or exit 1;
                connect($rex, sockaddr_un($socket)) or exit 1;
                my $reader = fork();
                defined $reader or exit 1;
                if (!$reader) {
                    copy_stream($peer, $rex);
                    exit 0;
                }
                copy_stream($rex, $peer);
                kill 'TERM', $reader;
                waitpid($reader, 0);
                exit 0;
            }
            open STDIN, '<&', $peer or die $!;
            open STDOUT, '>&', $peer or die $!;
            close $peer;
            exec '/usr/local/bin/rex', '__internal', 'autostart-status';
            exit 127;
        }
        close $peer;
    }
    exit 1;
}
my @args = $first ? ('-f', 'debian') : ();
exec '/usr/lib/busybox', 'login', @args or die "login: $!";

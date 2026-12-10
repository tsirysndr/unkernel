# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run on a raw guest login PTY. SSH EOF closes the child's stdin independently
# of stdout and stderr. Frame each output stream so PTY traffic stays private.
use strict;
use warnings;
use IPC::Open3;
use IO::Select;
use Symbol qw(gensym);
binmode STDIN;
binmode STDOUT;
$| = 1;
my $hc = '/usr/local/bin/herdr-core';
my $op = shift;
my @command;
if ($op eq 'platform') { @command = ('/usr/bin/uname', '-sm') }
elsif ($op eq 'locate') { @command = ('/bin/sh', '-c', 'test -x /usr/local/bin/herdr-core && echo /usr/local/bin/herdr-core') }
elsif ($op eq 'version') { @command = ($hc, '--version') }
elsif ($op eq 'connect') {
    my $session = $ARGV[0] // 'default';
    my $state = $ENV{XDG_STATE_HOME} || "$ENV{HOME}/.local/state";
    # A BSD login can remove its runtime directory on logout. Keep new core
    # sockets in the guest user's home and reuse a listening core on reconnect.
    $ENV{HC_SOCKET} = "$ENV{HOME}/.hc-sockets/$session.sock";
    if (open my $lock, '<', "$state/herdr-core/$session/core.lock") {
        my $socket = <$lock>;
        $ENV{HC_SOCKET} = $socket if defined $socket && -S $socket;
    }
    @command = ($hc, 'connect', @ARGV ? ('--session', $session) : ());
}
else { die 'unknown Herdr operation' }

sub frame { print pack('CN', $_[0], length($_[1])), $_[1] or die 'PTY closed' }
sub take_bytes {
    my ($n) = @_;
    my $value = '';
    while (length($value) < $n) {
        my $got = sysread(STDIN, $value, $n - length($value), length($value));
        return undef unless $got;
    }
    return $value;
}
print "\x1eHC_READY\x1f";
my ($input, $output, $error) = (undef, undef, gensym);
my $child = eval { open3($input, $output, $error, @command) };
unless ($child) { frame(1, "cannot start $command[0]\n"); frame(2, pack('N',127)); exit }
my $reader = fork();
if (!defined $reader) { kill 'TERM', $child; die 'cannot start input reader' }
if (!$reader) {
    close $output; close $error;
    while (defined(my $header = take_bytes(4))) {
        my $size = unpack('N', $header);
        last if !$size || $size > 65536;
        my $bytes = take_bytes($size);
        last unless defined $bytes;
        print {$input} $bytes or last;
    }
    close $input;
    exit;
}
close $input;
local $SIG{HUP} = local $SIG{TERM} = sub { kill 'TERM', $reader, $child; exit 1 };
my $select = IO::Select->new($output, $error);
my $err_fd = fileno($error);
while ($select->count) {
    for my $fh ($select->can_read) {
        my $n = sysread($fh, my $bytes, 16384);
        if ($n) { frame(fileno($fh) == $err_fd ? 1 : 0, $bytes) }
        else { $select->remove($fh); close $fh }
    }
}
waitpid($child, 0);
my $status = $? & 127 ? 128 + ($? & 127) : $? >> 8;
kill 'TERM', $reader;
waitpid($reader, 0);
frame(2, pack('N', $status));
__END__

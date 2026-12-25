#!/usr/bin/perl
# A web server of one page for the NW segment: `serve.pl <port> <file>`.
# Every machine of the segment has perl-base; not every one has python.
use strict;
use warnings;
use IO::Socket::INET;

my ($port, $file) = @ARGV;
defined $file or die "usage: serve.pl <port> <file>\n";
$SIG{CHLD} = 'IGNORE';
my $server = IO::Socket::INET->new(
    LocalAddr => '0.0.0.0',
    LocalPort => $port,
    Listen    => 16,
    ReuseAddr => 1,
) or die "cannot listen on $port: $!\n";
$| = 1;
print "serving\n";
while (1) {
    my $client = $server->accept() or next;
    my $child = fork();
    if (!defined $child || $child) { close $client; next; }
    close $server;
    while (my $line = <$client>) { last if $line =~ /^\r?\n\z/; }
    open(my $page, '<:raw', $file) or exit 1;
    binmode $client;
    my $size = -s $page;
    print $client "HTTP/1.0 200 OK\r\nContent-Length: $size\r\nConnection: close\r\n\r\n";
    my $buffer;
    while (read($page, $buffer, 65536)) { print $client $buffer or last; }
    close $client;
    exit 0;
}

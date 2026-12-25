#!/usr/bin/perl
# A web server of one page for the NW segment: `serve.pl <port> <file>
# [<address>]`, on every IPv4 address unless one is given.
# Every machine of the segment has perl-base; not every one has python.
use strict;
use warnings;
use Socket qw(:DEFAULT inet_pton pack_sockaddr_in6 AF_INET6);
use IO::Socket;

my ($port, $file, $address) = @ARGV;
defined $file or die "usage: serve.pl <port> <file> [<address>]\n";
$address //= '0.0.0.0';
$SIG{CHLD} = 'IGNORE';
my $six = $address =~ /:/;
my $server;
socket($server, $six ? AF_INET6 : AF_INET, SOCK_STREAM, 0) or die "no socket: $!\n";
setsockopt($server, SOL_SOCKET, SO_REUSEADDR, 1);
my $where = $six
    ? pack_sockaddr_in6($port, inet_pton(AF_INET6, $address))
    : pack_sockaddr_in($port, inet_aton($address));
bind($server, $where) && listen($server, 16) or die "cannot listen on $address $port: $!\n";
$| = 1;
print "serving\n";
while (1) {
    my $client;
    accept($client, $server) or next;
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

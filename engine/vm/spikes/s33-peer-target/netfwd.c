/*
 * S33-N: a minimal forwarder between stream connections on a host socket
 * file and one TCP port of a guest that is reached only through raw Ethernet
 * frames on a file descriptor (the other end of the virtual machine's
 * "file handle" network card).
 *
 * It is not a network stack. It answers address resolution for one address
 * (the gateway it pretends to be), opens one TCP connection to the guest's
 * port for each connection accepted on the socket file, and copies bytes both
 * ways. Every other frame from the guest is counted and dropped: the guest
 * reaches nothing beyond this program.
 *
 *   netfwd --frame-fd N | --tap NAME (Linux, for testing)
 *          --listen PATH --stats PATH
 *          [--gw-ip 192.168.127.1] [--guest-ip 192.168.127.2]
 *          [--guest-mac 02:33:00:00:00:02] [--port 22] [--mtu 1500]
 *          [--test-drop PERMILLE] [--test-drop-in PERMILLE]
 *                                   (testing only: lose that share of the data
 *                                    segments we send / we receive)
 *
 * It prints "ready" on standard output once the socket file accepts, and
 * writes its counters as JSON to the stats file when it gets SIGTERM or
 * SIGINT (and on SIGUSR1, without stopping).
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#ifdef __linux__
#include <linux/if.h>
#include <linux/if_tun.h>
#include <sys/ioctl.h>
#include <sys/random.h>
#endif

#define MAX_CONN 16
#define TOGUEST_CAP (4u << 20)   /* bytes read from the host, not yet acknowledged by the guest */
#define TOHOST_CAP (4u << 20)    /* our receive window: bytes from the guest not yet written */
#define MAX_INFLIGHT (2u << 20)  /* bytes in flight towards the guest */
#define RTO_MIN_MS 200
#define RTO_MAX_MS 3200
#define SYN_TRIES 8
#define OUR_SCALE 7
#define OOO_MAX 4096              /* segments from the guest kept while a hole before them is open */

#define F_FIN 0x01
#define F_SYN 0x02
#define F_RST 0x04
#define F_PSH 0x08
#define F_ACK 0x10

/* ---- counters ---------------------------------------------------------- */

static struct {
    uint64_t frames_in, frames_out, bytes_frames_in, bytes_frames_out;
    uint64_t arp_replies, arp_requests_sent, arp_other;
    uint64_t drop_ipv6, drop_other_ethertype, drop_short;
    uint64_t drop_out_tcp, drop_out_udp, drop_out_icmp, drop_out_other; /* to anything but us */
    uint64_t drop_gw_tcp, drop_gw_udp, drop_gw_icmp, drop_gw_other;     /* to us, not our connection */
    uint64_t tcp_no_conn, out_of_order, rto_retransmits, fast_retransmits, zero_window_probes;
    uint64_t frame_write_retries, conns_opened, conns_closed, conns_reset, conns_failed;
    uint64_t bytes_to_guest, bytes_to_host;
    uint64_t test_dropped, test_dropped_in, dup_acks_sent;
    uint32_t max_frame_in, max_frame_out;
} st;

/* ---- byte queue -------------------------------------------------------- */

struct bq {
    uint8_t *buf;
    size_t head, len, cap;
};

static void bq_init(struct bq *q, size_t cap) {
    q->buf = malloc(cap);
    if (!q->buf) { perror("malloc"); exit(3); }
    q->head = q->len = 0;
    q->cap = cap;
}
static void bq_free(struct bq *q) { free(q->buf); q->buf = NULL; q->head = q->len = q->cap = 0; }
static size_t bq_room(const struct bq *q) { return q->cap - q->len; }
static uint8_t *bq_tail(struct bq *q, size_t want) {
    /* Contiguous space for `want` bytes at the end; moves the data to the
     * front when needed. */
    if (q->head + q->len + want > q->cap) {
        memmove(q->buf, q->buf + q->head, q->len);
        q->head = 0;
    }
    return q->buf + q->head + q->len;
}
static void bq_grow(struct bq *q, size_t n) { q->len += n; }
static void bq_push(struct bq *q, const uint8_t *p, size_t n) {
    memcpy(bq_tail(q, n), p, n);
    q->len += n;
}
static uint8_t *bq_at(struct bq *q, size_t off) { return q->buf + q->head + off; }
static void bq_drop(struct bq *q, size_t n) {
    if (n >= q->len) { q->head = q->len = 0; return; }
    q->head += n;
    q->len -= n;
}

/* ---- configuration ----------------------------------------------------- */

static int frame_fd = -1;
static int listen_fd = -1;
static uint8_t gw_mac[6] = {0x02, 0x33, 0x00, 0x00, 0x00, 0x01};
static uint8_t guest_mac[6];
static int guest_mac_known = 0;
static uint32_t gw_ip, guest_ip; /* network order */
static uint16_t guest_port = 22;
static int mtu = 1500;
static const char *stats_path = NULL;
static const char *listen_path = NULL;
static uint16_t ip_id = 1;
static volatile sig_atomic_t want_stop = 0, want_stats = 0;
static int write_blocked = 0; /* the last frame write failed for lack of buffer space */
static unsigned test_drop = 0;  /* per mille of data segments silently dropped (testing only) */
static unsigned test_drop_in = 0; /* the same for data segments from the guest */

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

static uint32_t rand32(void) {
#ifdef __APPLE__
    return arc4random();
#else
    uint32_t v;
    if (getrandom(&v, sizeof v, 0) != sizeof v) v = (uint32_t)now_ms() * 2654435761u;
    return v;
#endif
}

static void logf_(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "netfwd: ");
    vfprintf(stderr, fmt, ap);
    fprintf(stderr, "\n");
    va_end(ap);
}

/* ---- connections ------------------------------------------------------- */

enum cstate { C_FREE = 0, C_SYN_SENT, C_EST };

struct seg {
    uint32_t seq;
    uint32_t len;
    uint8_t *data;
};

struct conn {
    enum cstate state;
    int id;
    int hostfd;
    uint16_t lport;
    uint32_t iss, snd_una, snd_nxt, rcv_nxt;
    uint32_t peer_wnd;
    int peer_scale, wscale_ok, mss;
    struct bq toguest, tohost;
    int host_eof, host_wr_shut, peer_fin, fin_acked;
    int need_ack, dupacks;
    uint32_t last_adv;
    uint64_t last_progress, syn_at, rto;
    int syn_tries;
    uint64_t opened_at, in_bytes, out_bytes;
    struct seg ooo[OOO_MAX];      /* sorted by sequence number */
    int n_ooo;
    int sack_ok;                  /* the guest takes selective acknowledgements */
    uint32_t last_ooo_seq;        /* the segment after a hole received last */
    uint32_t ooo_fin_at;
    int ooo_fin;
};

static struct conn conns[MAX_CONN];
static int next_conn_id = 1;
static uint16_t next_lport = 40000;

static uint32_t seqdiff(uint32_t a, uint32_t b) { return a - b; }
static int seq_lt(uint32_t a, uint32_t b) { return (int32_t)(a - b) < 0; }
static int seq_le(uint32_t a, uint32_t b) { return (int32_t)(a - b) <= 0; }

/* ---- checksums and frames ---------------------------------------------- */

static uint32_t sum16(const uint8_t *p, size_t n, uint32_t s) {
    while (n > 1) { s += (uint32_t)p[0] << 8 | p[1]; p += 2; n -= 2; }
    if (n) s += (uint32_t)p[0] << 8;
    return s;
}
static uint16_t fold(uint32_t s) {
    while (s >> 16) s = (s & 0xffff) + (s >> 16);
    return (uint16_t)~s;
}

static uint8_t frame[65600];

static int send_frame(size_t len) {
    ssize_t n = write(frame_fd, frame, len);
    if (n < 0) {
        if (errno == ENOBUFS || errno == EAGAIN || errno == EWOULDBLOCK) {
            st.frame_write_retries++;
            write_blocked = 1;
            return -1;
        }
        logf_("frame write: %s", strerror(errno));
        return -1;
    }
    st.frames_out++;
    st.bytes_frames_out += (uint64_t)len;
    if (len > st.max_frame_out) st.max_frame_out = (uint32_t)len;
    return 0;
}

static void eth_header(const uint8_t *dst, uint16_t type) {
    memcpy(frame, dst, 6);
    memcpy(frame + 6, gw_mac, 6);
    frame[12] = (uint8_t)(type >> 8);
    frame[13] = (uint8_t)type;
}

static void send_arp(uint16_t op, const uint8_t *tmac, uint32_t tip) {
    static const uint8_t bcast[6] = {0xff, 0xff, 0xff, 0xff, 0xff, 0xff};
    static const uint8_t zero[6] = {0};
    eth_header(op == 1 ? bcast : tmac, 0x0806);
    uint8_t *a = frame + 14;
    a[0] = 0; a[1] = 1; a[2] = 0x08; a[3] = 0; a[4] = 6; a[5] = 4;
    a[6] = 0; a[7] = (uint8_t)op;
    memcpy(a + 8, gw_mac, 6);
    memcpy(a + 14, &gw_ip, 4);
    memcpy(a + 18, op == 1 ? zero : tmac, 6);
    memcpy(a + 24, &tip, 4);
    memset(frame + 42, 0, 18);
    send_frame(60);
}

static uint32_t rcv_window(struct conn *c) {
    return (uint32_t)(TOHOST_CAP - c->tohost.len);
}

/* The window we tell the guest: our free space rounded down to a step, so
 * that it stays the same from one acknowledgement to the next. A guest counts
 * repeated acknowledgements as a sign of loss only when the window in them
 * does not change; with the exact free space it changes all the time and
 * every loss costs a retransmission timeout instead. */
#define WND_STEP (256u << 10)
static uint32_t adv_window(struct conn *c) { return rcv_window(c) & ~(WND_STEP - 1); }

/* Up to four ranges of what we hold beyond the hole, the one with the
 * segment received last first (RFC 2018). Gives the number of ranges; the
 * edges go to b[0..2n-1]. */
static int sack_blocks(struct conn *c, uint32_t *b) {
    uint32_t ls[OOO_MAX > 64 ? 64 : OOO_MAX], le[OOO_MAX > 64 ? 64 : OOO_MAX];
    int nr = 0;
    for (int i = 0; i < c->n_ooo && nr < 64; i++) {
        uint32_t a = c->ooo[i].seq, e = c->ooo[i].seq + c->ooo[i].len;
        if (nr > 0 && seq_le(a, le[nr - 1])) {
            if (seq_lt(le[nr - 1], e)) le[nr - 1] = e;
        } else {
            ls[nr] = a;
            le[nr] = e;
            nr++;
        }
    }
    if (nr == 0) return 0;
    int first = 0;
    for (int i = 0; i < nr; i++)
        if (seq_le(ls[i], c->last_ooo_seq) && seq_lt(c->last_ooo_seq, le[i])) { first = i; break; }
    int n = 0;
    b[2 * n] = ls[first]; b[2 * n + 1] = le[first]; n++;
    for (int i = 0; i < nr && n < 4; i++) {
        if (i == first) continue;
        b[2 * n] = ls[i]; b[2 * n + 1] = le[i]; n++;
    }
    return n;
}

static int send_seg(struct conn *c, uint8_t flags, uint32_t seq, const uint8_t *data, size_t len) {
    if (!guest_mac_known) return -1;
    int syn = (flags & F_SYN) != 0;
    uint32_t sack[8];
    int nsack = (!syn && (flags & F_ACK) && c->sack_ok) ? sack_blocks(c, sack) : 0;
    size_t thl = syn ? 32 : 20 + (nsack ? 4 + 8 * (size_t)nsack : 0);
    size_t iplen = 20 + thl + len;
    eth_header(guest_mac, 0x0800);
    uint8_t *ip = frame + 14;
    ip[0] = 0x45; ip[1] = 0;
    ip[2] = (uint8_t)(iplen >> 8); ip[3] = (uint8_t)iplen;
    ip[4] = (uint8_t)(ip_id >> 8); ip[5] = (uint8_t)ip_id; ip_id++;
    ip[6] = 0x40; ip[7] = 0; /* don't fragment */
    ip[8] = 64; ip[9] = 6; ip[10] = ip[11] = 0;
    memcpy(ip + 12, &gw_ip, 4);
    memcpy(ip + 16, &guest_ip, 4);
    uint16_t ics = fold(sum16(ip, 20, 0));
    ip[10] = (uint8_t)(ics >> 8); ip[11] = (uint8_t)ics;

    uint8_t *t = ip + 20;
    uint16_t sport = c->lport, dport = guest_port;
    uint32_t ack = c->rcv_nxt;
    t[0] = (uint8_t)(sport >> 8); t[1] = (uint8_t)sport;
    t[2] = (uint8_t)(dport >> 8); t[3] = (uint8_t)dport;
    t[4] = (uint8_t)(seq >> 24); t[5] = (uint8_t)(seq >> 16); t[6] = (uint8_t)(seq >> 8); t[7] = (uint8_t)seq;
    if (!(flags & F_ACK)) ack = 0;
    t[8] = (uint8_t)(ack >> 24); t[9] = (uint8_t)(ack >> 16); t[10] = (uint8_t)(ack >> 8); t[11] = (uint8_t)ack;
    t[12] = (uint8_t)((thl / 4) << 4);
    t[13] = flags;
    uint32_t adv = syn ? rcv_window(c) : adv_window(c);
    uint32_t field;
    if (syn) {
        field = adv > 65535 ? 65535 : adv;
    } else {
        field = c->wscale_ok ? adv >> OUR_SCALE : adv;
        if (field > 65535) field = 65535;
    }
    c->last_adv = c->wscale_ok && !syn ? field << OUR_SCALE : field;
    t[14] = (uint8_t)(field >> 8); t[15] = (uint8_t)field;
    t[16] = t[17] = 0; t[18] = t[19] = 0;
    if (syn) {
        /* maximum segment size, selective acknowledgements, window scale */
        uint16_t mss = (uint16_t)(mtu - 40);
        t[20] = 2; t[21] = 4; t[22] = (uint8_t)(mss >> 8); t[23] = (uint8_t)mss;
        t[24] = 1; t[25] = 1; t[26] = 4; t[27] = 2;
        t[28] = 1; t[29] = 3; t[30] = 3; t[31] = OUR_SCALE;
    } else if (nsack) {
        uint8_t *o = t + 20;
        o[0] = 1; o[1] = 1; o[2] = 5; o[3] = (uint8_t)(2 + 8 * nsack);
        for (int i = 0; i < 2 * nsack; i++) {
            uint32_t v = sack[i];
            o[4 + 4 * i] = (uint8_t)(v >> 24); o[5 + 4 * i] = (uint8_t)(v >> 16);
            o[6 + 4 * i] = (uint8_t)(v >> 8); o[7 + 4 * i] = (uint8_t)v;
        }
    }
    if (len) memcpy(t + thl, data, len);
    uint32_t s = 0;
    s = sum16(ip + 12, 8, s);
    s += 6;
    s += (uint32_t)(thl + len);
    s = sum16(t, thl + len, s);
    uint16_t tcs = fold(s);
    t[16] = (uint8_t)(tcs >> 8); t[17] = (uint8_t)tcs;
    size_t flen = 14 + iplen;
    if (flen < 60) { memset(frame + flen, 0, 60 - flen); flen = 60; }
    if (test_drop && len > 0 && rand32() % 1000 < test_drop) {
        st.test_dropped++;
        return 0; /* as if the frame was lost on the way */
    }
    if (send_frame(flen) < 0) return -1;
    if (flags & F_ACK) c->need_ack = 0;
    return 0;
}

static void conn_close(struct conn *c, const char *why) {
    if (c->state == C_FREE) return;
    logf_("conn %d closed (%s): %llu bytes to the guest, %llu bytes to the host, %llu ms",
          c->id, why, (unsigned long long)c->out_bytes, (unsigned long long)c->in_bytes,
          (unsigned long long)(now_ms() - c->opened_at));
    if (c->hostfd >= 0) close(c->hostfd);
    c->hostfd = -1;
    for (int i = 0; i < c->n_ooo; i++) free(c->ooo[i].data);
    c->n_ooo = 0;
    bq_free(&c->toguest);
    bq_free(&c->tohost);
    c->state = C_FREE;
    st.conns_closed++;
}

static void conn_reset(struct conn *c, const char *why) {
    if (c->state == C_EST) send_seg(c, F_RST | F_ACK, c->snd_nxt, NULL, 0);
    st.conns_reset++;
    conn_close(c, why);
}

static void conn_open(int hostfd) {
    struct conn *c = NULL;
    for (int i = 0; i < MAX_CONN; i++)
        if (conns[i].state == C_FREE) { c = &conns[i]; break; }
    if (!c) { logf_("too many connections"); close(hostfd); st.conns_failed++; return; }
    memset(c, 0, sizeof *c);
    c->id = next_conn_id++;
    c->hostfd = hostfd;
    c->lport = next_lport++;
    if (next_lport > 60000) next_lport = 40000;
    c->iss = rand32();
    c->snd_una = c->iss;
    c->snd_nxt = c->iss + 1;
    c->mss = mtu - 40;
    c->rto = RTO_MIN_MS;
    bq_init(&c->toguest, TOGUEST_CAP);
    bq_init(&c->tohost, TOHOST_CAP);
    c->state = C_SYN_SENT;
    c->opened_at = c->syn_at = now_ms();
    c->syn_tries = 1;
    st.conns_opened++;
    if (!guest_mac_known) send_arp(1, NULL, guest_ip);
    send_seg(c, F_SYN, c->iss, NULL, 0);
    logf_("conn %d opened (local port %u)", c->id, c->lport);
}

/* Send what the window allows; a FIN once the host side has ended and all
 * data is out. */
static void pump(struct conn *c) {
    if (c->state != C_EST) return;
    for (;;) {
        uint32_t inflight = seqdiff(c->snd_nxt, c->snd_una);
        if (inflight > c->toguest.len) break; /* the FIN is in flight */
        size_t avail = c->toguest.len - inflight;
        uint32_t wnd = c->peer_wnd < MAX_INFLIGHT ? c->peer_wnd : MAX_INFLIGHT;
        if (avail > 0) {
            if (inflight >= wnd) break;
            size_t n = avail;
            if (n > (size_t)c->mss) n = (size_t)c->mss;
            if (n > wnd - inflight) n = wnd - inflight;
            if (send_seg(c, F_ACK | F_PSH, c->snd_nxt, bq_at(&c->toguest, inflight), n) < 0) break;
            if (inflight == 0) c->last_progress = now_ms();
            c->snd_nxt += (uint32_t)n;
            continue;
        }
        if (c->host_eof && !c->fin_acked) {
            if (send_seg(c, F_ACK | F_FIN, c->snd_nxt, NULL, 0) < 0) break;
            if (inflight == 0) c->last_progress = now_ms();
            c->snd_nxt += 1;
        }
        break;
    }
}

static void host_write(struct conn *c) {
    while (c->tohost.len > 0) {
        ssize_t n = write(c->hostfd, bq_at(&c->tohost, 0), c->tohost.len);
        if (n < 0) {
            if (errno == EAGAIN || errno == EWOULDBLOCK) break;
            conn_reset(c, "host write failed");
            return;
        }
        bq_drop(&c->tohost, (size_t)n);
        c->in_bytes += (uint64_t)n;
        st.bytes_to_host += (uint64_t)n;
    }
    /* Tell the guest the window opened again, before it has to probe. */
    if (c->state == C_EST && adv_window(c) > c->last_adv)
        send_seg(c, F_ACK, c->snd_nxt, NULL, 0);
    if (c->peer_fin && c->tohost.len == 0 && !c->host_wr_shut) {
        shutdown(c->hostfd, SHUT_WR);
        c->host_wr_shut = 1;
    }
}

static void host_read(struct conn *c) {
    while (!c->host_eof && bq_room(&c->toguest) > 0) {
        size_t want = bq_room(&c->toguest);
        if (want > (256u << 10)) want = 256u << 10;
        ssize_t n = read(c->hostfd, bq_tail(&c->toguest, want), want);
        if (n < 0) {
            if (errno == EAGAIN || errno == EWOULDBLOCK) break;
            c->host_eof = 1;
            break;
        }
        if (n == 0) { c->host_eof = 1; break; }
        bq_grow(&c->toguest, (size_t)n);
        c->out_bytes += (uint64_t)n;
        st.bytes_to_guest += (uint64_t)n;
    }
    pump(c);
}

static void maybe_done(struct conn *c) {
    if (c->state == C_EST && c->fin_acked && c->peer_fin && c->tohost.len == 0)
        conn_close(c, "both sides finished");
}

/* ---- frames from the guest --------------------------------------------- */

static void deliver(struct conn *c, const uint8_t *p, size_t n) {
    if (n > bq_room(&c->tohost)) n = bq_room(&c->tohost);
    bq_push(&c->tohost, p, n);
    c->rcv_nxt += (uint32_t)n;
}

static void keep_ooo(struct conn *c, uint32_t seq, const uint8_t *p, size_t n) {
    c->last_ooo_seq = seq;
    if (seqdiff(seq + (uint32_t)n, c->rcv_nxt) > rcv_window(c)) return; /* beyond our window */
    /* new segments mostly come after the ones we have: look from the end */
    int at = c->n_ooo;
    while (at > 0 && seq_lt(seq, c->ooo[at - 1].seq)) at--;
    if (at > 0 && c->ooo[at - 1].seq == seq && c->ooo[at - 1].len >= n) return; /* have it */
    if (at > 0 && seq_le(seq + (uint32_t)n, c->ooo[at - 1].seq + c->ooo[at - 1].len)) return; /* inside one we have */
    if (c->n_ooo == OOO_MAX) return;
    uint8_t *d = malloc(n);
    if (!d) return;
    memcpy(d, p, n);
    memmove(&c->ooo[at + 1], &c->ooo[at], (size_t)(c->n_ooo - at) * sizeof c->ooo[0]);
    c->ooo[at].seq = seq;
    c->ooo[at].len = (uint32_t)n;
    c->ooo[at].data = d;
    c->n_ooo++;
}

/* Take whatever kept segments now follow on. */
static void drain_ooo(struct conn *c) {
    int k = 0;
    while (k < c->n_ooo && seq_le(c->ooo[k].seq, c->rcv_nxt)) {
        struct seg *s = &c->ooo[k];
        uint32_t end = s->seq + s->len;
        if (seq_lt(c->rcv_nxt, end)) deliver(c, s->data + seqdiff(c->rcv_nxt, s->seq), seqdiff(end, c->rcv_nxt));
        free(s->data);
        k++;
    }
    if (k) {
        memmove(&c->ooo[0], &c->ooo[k], (size_t)(c->n_ooo - k) * sizeof c->ooo[0]);
        c->n_ooo -= k;
    }
    if (c->ooo_fin && c->ooo_fin_at == c->rcv_nxt && !c->peer_fin) {
        c->rcv_nxt += 1;
        c->peer_fin = 1;
    }
}

static void tcp_in(const uint8_t *ip, size_t ihl, size_t iplen) {
    const uint8_t *t = ip + ihl;
    size_t tlen = iplen - ihl;
    if (tlen < 20) { st.drop_short++; return; }
    uint16_t sport = (uint16_t)(t[0] << 8 | t[1]);
    uint16_t dport = (uint16_t)(t[2] << 8 | t[3]);
    uint32_t seq = (uint32_t)t[4] << 24 | (uint32_t)t[5] << 16 | (uint32_t)t[6] << 8 | t[7];
    uint32_t ack = (uint32_t)t[8] << 24 | (uint32_t)t[9] << 16 | (uint32_t)t[10] << 8 | t[11];
    size_t thl = (size_t)(t[12] >> 4) * 4;
    uint8_t flags = t[13];
    uint32_t window = (uint32_t)(t[14] << 8 | t[15]);
    if (thl < 20 || thl > tlen) { st.drop_short++; return; }
    const uint8_t *payload = t + thl;
    size_t plen = tlen - thl;
    if (test_drop_in && plen > 0 && rand32() % 1000 < test_drop_in) {
        st.test_dropped_in++;
        return; /* as if the frame was lost on the way */
    }

    struct conn *c = NULL;
    if (sport == guest_port)
        for (int i = 0; i < MAX_CONN; i++)
            if (conns[i].state != C_FREE && conns[i].lport == dport) { c = &conns[i]; break; }
    if (!c) {
        if (sport == guest_port) st.tcp_no_conn++;
        else st.drop_gw_tcp++;
        return;
    }
    if (flags & F_RST) { st.conns_reset++; conn_close(c, "reset by the guest"); return; }

    if (c->state == C_SYN_SENT) {
        if ((flags & (F_SYN | F_ACK)) != (F_SYN | F_ACK) || ack != c->iss + 1) return;
        c->rcv_nxt = seq + 1;
        c->snd_una = ack;
        c->wscale_ok = 0;
        c->peer_scale = 0;
        c->sack_ok = 0;
        const uint8_t *o = t + 20, *end = t + thl;
        while (o < end) {
            if (*o == 0) break;
            if (*o == 1) { o++; continue; }
            if (o + 1 >= end || o[1] < 2 || o + o[1] > end) break;
            if (o[0] == 2 && o[1] == 4) {
                int m = o[2] << 8 | o[3];
                if (m < c->mss) c->mss = m;
            } else if (o[0] == 4 && o[1] == 2) {
                c->sack_ok = 1;
            } else if (o[0] == 3 && o[1] == 3) {
                c->wscale_ok = 1;
                c->peer_scale = o[2] > 14 ? 14 : o[2];
            }
            o += o[1];
        }
        c->peer_wnd = window;
        c->state = C_EST;
        c->rto = RTO_MIN_MS;
        c->need_ack = 1;
        logf_("conn %d established: mss %d, window scale %s (%d), selective acknowledgements %s", c->id,
              c->mss, c->wscale_ok ? "yes" : "no", c->peer_scale, c->sack_ok ? "yes" : "no");
        return;
    }

    /* established */
    if (flags & F_SYN) { c->need_ack = 1; return; } /* a repeated SYN-ACK: our ACK was lost */
    uint32_t old_wnd = c->peer_wnd;
    if (flags & F_ACK) {
        uint32_t delta = seqdiff(ack, c->snd_una);
        if (seq_lt(c->snd_una, ack) && seq_le(ack, c->snd_nxt)) {
            if (delta > c->toguest.len) { c->fin_acked = 1; bq_drop(&c->toguest, c->toguest.len); }
            else bq_drop(&c->toguest, delta);
            c->snd_una = ack;
            c->dupacks = 0;
            c->rto = RTO_MIN_MS;
            c->last_progress = now_ms();
        }
        c->peer_wnd = window << c->peer_scale;
        if (delta == 0 && plen == 0 && !(flags & F_FIN) && c->snd_nxt != c->snd_una && c->peer_wnd == old_wnd) {
            if (++c->dupacks == 3) {
                c->snd_nxt = c->snd_una; /* go back and send again from the first unacknowledged byte */
                st.fast_retransmits++;
            }
        }
    }
    uint32_t fin_at = seq + (uint32_t)plen;
    if (plen > 0) {
        if (seq_le(seq, c->rcv_nxt) && seq_lt(c->rcv_nxt, fin_at)) {
            /* in order (or a retransmission that reaches past what we have) */
            deliver(c, payload + seqdiff(c->rcv_nxt, seq), seqdiff(fin_at, c->rcv_nxt));
            drain_ooo(c);
        } else if (seq_lt(c->rcv_nxt, seq)) {
            st.out_of_order++;
            keep_ooo(c, seq, payload, plen);
            /* One acknowledgement for every segment after a hole, at once and
             * not merged with the others: three of them in a row are what
             * makes the guest send the missing one again. */
            send_seg(c, F_ACK, c->snd_nxt, NULL, 0);
            st.dup_acks_sent++;
        }
        c->need_ack = 1;
    }
    if (flags & F_FIN) {
        if (fin_at == c->rcv_nxt && !c->peer_fin) {
            c->rcv_nxt += 1;
            c->peer_fin = 1;
        } else if (seq_lt(c->rcv_nxt, fin_at)) {
            c->ooo_fin = 1; /* the end, after a hole; taken when the hole is filled */
            c->ooo_fin_at = fin_at;
        }
        c->need_ack = 1;
    }
}

static void frame_in(const uint8_t *f, size_t n) {
    st.frames_in++;
    st.bytes_frames_in += (uint64_t)n;
    if (n > st.max_frame_in) st.max_frame_in = (uint32_t)n;
    if (n < 14) { st.drop_short++; return; }
    uint16_t type = (uint16_t)(f[12] << 8 | f[13]);
    if (type == 0x0806) {
        if (n < 42) { st.drop_short++; return; }
        const uint8_t *a = f + 14;
        uint16_t op = (uint16_t)(a[6] << 8 | a[7]);
        uint32_t sip, tip;
        memcpy(&sip, a + 14, 4);
        memcpy(&tip, a + 24, 4);
        if (sip == guest_ip) { memcpy(guest_mac, a + 8, 6); guest_mac_known = 1; }
        if (op == 1 && tip == gw_ip) {
            send_arp(2, a + 8, sip);
            st.arp_replies++;
        } else if (op == 2 && sip == guest_ip) {
            /* the answer to our own question */
        } else {
            st.arp_other++;
        }
        return;
    }
    if (type == 0x86dd) { st.drop_ipv6++; return; }
    if (type != 0x0800) { st.drop_other_ethertype++; return; }
    const uint8_t *ip = f + 14;
    if (n < 34 || (ip[0] >> 4) != 4) { st.drop_short++; return; }
    size_t ihl = (size_t)(ip[0] & 15) * 4;
    size_t iplen = (size_t)(ip[2] << 8 | ip[3]);
    if (ihl < 20 || iplen < ihl || 14 + iplen > n) { st.drop_short++; return; }
    uint8_t proto = ip[9];
    uint32_t sip, dip;
    memcpy(&sip, ip + 12, 4);
    memcpy(&dip, ip + 16, 4);
    if (dip != gw_ip) {
        if (proto == 6) st.drop_out_tcp++;
        else if (proto == 17) st.drop_out_udp++;
        else if (proto == 1) st.drop_out_icmp++;
        else st.drop_out_other++;
        return;
    }
    if (proto == 6 && sip == guest_ip) {
        if (!guest_mac_known) { memcpy(guest_mac, f + 6, 6); guest_mac_known = 1; }
        tcp_in(ip, ihl, iplen);
        return;
    }
    if (proto == 6) st.drop_gw_tcp++;
    else if (proto == 17) st.drop_gw_udp++;
    else if (proto == 1) st.drop_gw_icmp++;
    else st.drop_gw_other++;
}

/* ---- timers ------------------------------------------------------------ */

static void timers(void) {
    uint64_t t = now_ms();
    for (int i = 0; i < MAX_CONN; i++) {
        struct conn *c = &conns[i];
        if (c->state == C_SYN_SENT && t - c->syn_at >= 1000) {
            if (c->syn_tries >= SYN_TRIES) { st.conns_failed++; conn_close(c, "no answer to the connection request"); continue; }
            c->syn_tries++;
            c->syn_at = t;
            if (!guest_mac_known) send_arp(1, NULL, guest_ip);
            send_seg(c, F_SYN, c->iss, NULL, 0);
            continue;
        }
        if (c->state != C_EST) continue;
        uint32_t inflight = seqdiff(c->snd_nxt, c->snd_una);
        if (inflight > 0 && t - c->last_progress >= c->rto) {
            c->snd_nxt = c->snd_una;
            c->last_progress = t;
            c->rto = c->rto * 2 > RTO_MAX_MS ? RTO_MAX_MS : c->rto * 2;
            st.rto_retransmits++;
            pump(c);
        } else if (inflight == 0 && c->peer_wnd == 0 && c->toguest.len > 0 && t - c->last_progress >= c->rto) {
            /* zero window: send one byte so that the guest answers with its window */
            if (send_seg(c, F_ACK, c->snd_nxt, bq_at(&c->toguest, 0), 1) == 0) {
                c->snd_nxt += 1;
                st.zero_window_probes++;
            }
            c->last_progress = t;
        }
    }
}

/* ---- statistics -------------------------------------------------------- */

static void write_stats(void) {
    if (!stats_path) return;
    char tmp[4096];
    snprintf(tmp, sizeof tmp, "%s.tmp", stats_path);
    FILE *f = fopen(tmp, "w");
    if (!f) return;
    fprintf(f, "{\n");
#define S(name) fprintf(f, "  \"%s\": %llu,\n", #name, (unsigned long long)st.name)
    S(frames_in); S(frames_out); S(bytes_frames_in); S(bytes_frames_out);
    S(arp_replies); S(arp_requests_sent); S(arp_other);
    S(drop_ipv6); S(drop_other_ethertype); S(drop_short);
    S(drop_out_tcp); S(drop_out_udp); S(drop_out_icmp); S(drop_out_other);
    S(drop_gw_tcp); S(drop_gw_udp); S(drop_gw_icmp); S(drop_gw_other);
    S(tcp_no_conn); S(out_of_order); S(rto_retransmits); S(fast_retransmits); S(zero_window_probes);
    S(frame_write_retries); S(conns_opened); S(conns_closed); S(conns_reset); S(conns_failed);
    S(bytes_to_guest); S(bytes_to_host); S(max_frame_in); S(max_frame_out); S(test_dropped); S(test_dropped_in); S(dup_acks_sent);
#undef S
    fprintf(f, "  \"mtu\": %d\n}\n", mtu);
    fclose(f);
    rename(tmp, stats_path);
}

static void on_signal(int sig) {
    if (sig == SIGUSR1) want_stats = 1;
    else want_stop = 1;
}

/* ---- setup ------------------------------------------------------------- */

static void nonblock(int fd) {
    int fl = fcntl(fd, F_GETFL);
    fcntl(fd, F_SETFL, fl | O_NONBLOCK);
}

static int parse_mac(const char *s, uint8_t *m) {
    unsigned v[6];
    if (sscanf(s, "%x:%x:%x:%x:%x:%x", &v[0], &v[1], &v[2], &v[3], &v[4], &v[5]) != 6) return -1;
    for (int i = 0; i < 6; i++) m[i] = (uint8_t)v[i];
    return 0;
}

static void usage(void) {
    fprintf(stderr, "usage: netfwd (--frame-fd N | --tap NAME) --listen PATH --stats PATH [--gw-ip A] [--guest-ip A] [--guest-mac M] [--port P] [--mtu N] [--test-drop PERMILLE] [--test-drop-in PERMILLE]\n");
    exit(2);
}

int main(int argc, char **argv) {
    const char *tap = NULL;
    inet_pton(AF_INET, "192.168.127.1", &gw_ip);
    inet_pton(AF_INET, "192.168.127.2", &guest_ip);
    for (int i = 1; i < argc; i += 2) { /* every option takes one value */
        const char *a = argv[i];
        const char *v = i + 1 < argc ? argv[i + 1] : NULL;
        if (!v) usage();
        if (!strcmp(a, "--frame-fd")) frame_fd = atoi(v);
        else if (!strcmp(a, "--tap")) tap = v;
        else if (!strcmp(a, "--listen")) listen_path = v;
        else if (!strcmp(a, "--stats")) stats_path = v;
        else if (!strcmp(a, "--gw-ip")) { if (inet_pton(AF_INET, v, &gw_ip) != 1) usage(); }
        else if (!strcmp(a, "--guest-ip")) { if (inet_pton(AF_INET, v, &guest_ip) != 1) usage(); }
        else if (!strcmp(a, "--guest-mac")) { if (parse_mac(v, guest_mac)) usage(); guest_mac_known = 1; }
        else if (!strcmp(a, "--port")) guest_port = (uint16_t)atoi(v);
        else if (!strcmp(a, "--mtu")) mtu = atoi(v);
        else if (!strcmp(a, "--test-drop")) test_drop = (unsigned)atoi(v);
        else if (!strcmp(a, "--test-drop-in")) test_drop_in = (unsigned)atoi(v);
        else usage();
    }
    if ((frame_fd < 0 && !tap) || !listen_path || !stats_path || mtu < 576 || mtu > 65000) usage();
#ifdef __linux__
    if (tap) {
        frame_fd = open("/dev/net/tun", O_RDWR);
        if (frame_fd < 0) { perror("/dev/net/tun"); return 1; }
        struct ifreq ifr;
        memset(&ifr, 0, sizeof ifr);
        ifr.ifr_flags = IFF_TAP | IFF_NO_PI;
        strncpy(ifr.ifr_name, tap, IFNAMSIZ - 1);
        if (ioctl(frame_fd, TUNSETIFF, &ifr) < 0) { perror("TUNSETIFF"); return 1; }
    }
#else
    if (tap) { fprintf(stderr, "--tap is only for Linux\n"); return 2; }
#endif
    signal(SIGPIPE, SIG_IGN);
    signal(SIGTERM, on_signal);
    signal(SIGINT, on_signal);
    signal(SIGUSR1, on_signal);
    nonblock(frame_fd);

    struct sockaddr_un sa;
    memset(&sa, 0, sizeof sa);
    sa.sun_family = AF_UNIX;
    if (strlen(listen_path) >= sizeof sa.sun_path) { fprintf(stderr, "socket path too long\n"); return 2; }
    strcpy(sa.sun_path, listen_path);
    listen_fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (listen_fd < 0 || bind(listen_fd, (struct sockaddr *)&sa, sizeof sa) < 0 || listen(listen_fd, 8) < 0) {
        perror(listen_path);
        return 1;
    }
    chmod(listen_path, 0600);
    nonblock(listen_fd);
    if (!guest_mac_known) send_arp(1, NULL, guest_ip), st.arp_requests_sent++;
    printf("ready\n");
    fflush(stdout);

    static uint8_t rx[65600];
    struct pollfd pfd[2 + MAX_CONN];
    int map[2 + MAX_CONN];
    while (!want_stop) {
        if (want_stats) { want_stats = 0; write_stats(); }
        int np = 0;
        pfd[np].fd = frame_fd; pfd[np].events = POLLIN; map[np++] = -1;
        pfd[np].fd = listen_fd; pfd[np].events = POLLIN; map[np++] = -2;
        for (int i = 0; i < MAX_CONN; i++) {
            struct conn *c = &conns[i];
            if (c->state == C_FREE) continue;
            short ev = 0;
            if (c->state == C_EST && !c->host_eof && bq_room(&c->toguest) > 0) ev |= POLLIN;
            if (c->tohost.len > 0) ev |= POLLOUT;
            pfd[np].fd = c->hostfd; pfd[np].events = ev; map[np++] = i;
        }
        int timeout = write_blocked ? 1 : 20;
        write_blocked = 0;
        int r = poll(pfd, (nfds_t)np, timeout);
        if (r < 0 && errno != EINTR) { perror("poll"); break; }
        if (r > 0) {
            for (int k = 0; k < np; k++) {
                if (!pfd[k].revents) continue;
                if (map[k] == -1) {
                    for (int burst = 0; burst < 512; burst++) {
                        ssize_t n = read(frame_fd, rx, sizeof rx);
                        if (n <= 0) break;
                        frame_in(rx, (size_t)n);
                    }
                } else if (map[k] == -2) {
                    for (;;) {
                        int h = accept(listen_fd, NULL, NULL);
                        if (h < 0) break;
                        nonblock(h);
                        conn_open(h);
                    }
                } else {
                    struct conn *c = &conns[map[k]];
                    if (c->state == C_FREE) continue;
                    if (pfd[k].revents & POLLOUT) host_write(c);
                    if (c->state == C_FREE) continue;
                    if (pfd[k].revents & (POLLIN | POLLHUP | POLLERR)) {
                        if (c->state == C_EST && !c->host_eof && bq_room(&c->toguest) > 0) host_read(c);
                        else if ((pfd[k].revents & (POLLHUP | POLLERR)) && c->state == C_SYN_SENT) {
                            st.conns_failed++;
                            conn_close(c, "host side went away before the guest answered");
                        }
                    }
                }
            }
        }
        for (int i = 0; i < MAX_CONN; i++) {
            struct conn *c = &conns[i];
            if (c->state == C_FREE) continue;
            if (c->tohost.len > 0) host_write(c);
            if (c->state == C_FREE) continue;
            if (c->peer_fin && c->tohost.len == 0 && !c->host_wr_shut) {
                shutdown(c->hostfd, SHUT_WR);
                c->host_wr_shut = 1;
            }
            pump(c);
            if (c->need_ack && c->state == C_EST) send_seg(c, F_ACK, c->snd_nxt, NULL, 0);
            maybe_done(c);
        }
        timers();
    }
    for (int i = 0; i < MAX_CONN; i++) conn_close(&conns[i], "stopping");
    write_stats();
    unlink(listen_path);
    return 0;
}

// getaddrinfo-compatible resolver for glibc guests backed by the silex DNS
// stack: intercepts getaddrinfo/gethostbyname and resolves A and AAAA
// records over UDP against the aetheris dnscache (127.0.0.1:53 by default,
// override with SILEX_DNS=ip[:port]). Negative replies from the resolver
// (NXDOMAIN, empty answers) end here as EAI_NONAME instead of falling
// through to glibc NSS. Everything the silex resolver cannot answer
// (transport failure, named services, unsupported families) falls through to
// the next getaddrinfo, so the shim is safe wherever the cache is absent.
// Intended for /etc/ld.so.preload or LD_PRELOAD.
//
// Result nodes are one malloc holding the node and its sockaddr inline (the
// layout glibc's own getaddrinfo uses, so glibc's freeaddrinfo frees
// everything) plus one malloc for the canonname, so no override is needed.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>

#define SILEX_QUERY_MS 4000
#define SILEX_BUF 512

#define RES_OK 0
#define RES_NEG 1
#define RES_NODATA 2
#define RES_FAIL (-1)

static unsigned g_qid;

// "ip[:port]" from SILEX_DNS, default 127.0.0.1:53.
static int resolver_addr(struct in_addr *out, uint16_t *out_port) {
    const char *env = getenv("SILEX_DNS");
    char buf[64] = "127.0.0.1";
    uint16_t port = 53;
    if (env && *env) {
        size_t n = strlen(env);
        if (n >= sizeof buf) return -1;
        memcpy(buf, env, n + 1);
        char *colon = strchr(buf, ':');
        if (colon) {
            *colon = 0;
            long p = atol(colon + 1);
            if (p <= 0 || p > 65535) return -1;
            port = (uint16_t)p;
        }
    }
    if (inet_pton(AF_INET, buf, out) != 1) return -1;
    *out_port = port;
    return 0;
}

// First record of `qtype` from a DNS reply, walking compression pointers in
// the answer names and skipping the echoed question. Copies rdlen bytes of
// rdata into out. 1 found, 0 no such record, -1 malformed reply.
static int parse_addr(const unsigned char *buf, ssize_t n, int qtype,
                      unsigned char *out, size_t outlen) {
    if (n < 12) return -1;
    unsigned ancount = (buf[6] << 8) | buf[7];
    size_t i = 12;
    while (i < (size_t)n && buf[i] != 0) {
        if (buf[i] & 0xC0) return -1; // clients never compress the question
        i += 1 + buf[i];
    }
    if (i + 5 > (size_t)n) return -1;
    i += 5;
    for (unsigned k = 0; k < ancount; k++) {
        size_t hops = 0;
        for (;;) {
            if (i >= (size_t)n || hops++ > 32) return -1;
            if (buf[i] & 0xC0) { i += 2; break; }
            if (buf[i] == 0) { i += 1; break; }
            i += 1 + buf[i];
        }
        if (i + 10 > (size_t)n) return -1;
        unsigned ty = (buf[i] << 8) | buf[i + 1];
        unsigned rdlen = (buf[i + 8] << 8) | buf[i + 9];
        size_t rdata = i + 10;
        if (ty == (unsigned)qtype && rdlen == outlen && rdata + rdlen <= (size_t)n) {
            memcpy(out, buf + rdata, rdlen);
            return 1;
        }
        i = rdata + rdlen;
    }
    return 0;
}

// UDP lookup of one record type against the silex resolver.
// RES_OK: out filled; RES_NEG: NXDOMAIN; RES_NODATA: rcode 0 without the
// wanted record; RES_FAIL: transport failure or malformed reply.
static int dns_query(const char *name, int qtype, unsigned char *out, size_t outlen) {
    struct in_addr ns;
    uint16_t ns_port;
    if (resolver_addr(&ns, &ns_port) != 0) return RES_FAIL;
    unsigned char q[SILEX_BUF];
    size_t n = 12;
    g_qid = g_qid * 1103515245u + 12345u;
    g_qid ^= (unsigned)getpid();
    q[0] = (g_qid >> 8) & 0xFF;
    q[1] = g_qid & 0xFF;
    q[2] = 0x01; // RD
    q[3] = 0x00;
    q[4] = 0x00; q[5] = 0x01; // qdcount = 1
    q[6] = q[7] = q[8] = q[9] = q[10] = q[11] = 0;
    const char *p = name;
    while (*p) {
        if (*p == '.') { p++; continue; }
        const char *dot = strchr(p, '.');
        size_t lbl = dot ? (size_t)(dot - p) : strlen(p);
        if (lbl == 0 || lbl > 63 || n + 1 + lbl + 5 > sizeof q) return RES_FAIL;
        q[n++] = (unsigned char)lbl;
        memcpy(q + n, p, lbl);
        n += lbl;
        p += lbl;
    }
    if (n == 12) return RES_FAIL;
    q[n++] = 0;
    q[n++] = (unsigned char)((qtype >> 8) & 0xFF);
    q[n++] = (unsigned char)(qtype & 0xFF);
    q[n++] = 0; q[n++] = 1; // class IN
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    if (s < 0) return RES_FAIL;
    struct sockaddr_in sa = {0};
    sa.sin_family = AF_INET;
    sa.sin_port = htons(ns_port);
    sa.sin_addr = ns;
    int rc = RES_FAIL;
    if (sendto(s, q, n, 0, (struct sockaddr *)&sa, sizeof sa) == (ssize_t)n) {
        struct pollfd pfd = { .fd = s, .events = POLLIN, .revents = 0 };
        if (poll(&pfd, 1, SILEX_QUERY_MS) == 1) {
            unsigned char r[SILEX_BUF];
            ssize_t rn = recv(s, r, sizeof r, 0);
            if (rn < 12) {
                rc = RES_FAIL;
            } else {
                int rcode = r[3] & 0x0F;
                if (rcode == 3) {
                    rc = RES_NEG;
                } else if (rcode != 0) {
                    rc = RES_FAIL;
                } else {
                    int pr = parse_addr(r, rn, qtype, out, outlen);
                    rc = pr == 1 ? RES_OK : pr == 0 ? RES_NODATA : RES_FAIL;
                }
            }
        }
    }
    close(s);
    return rc;
}

typedef int (*gai_fn)(const char *, const char *, const struct addrinfo *, struct addrinfo **);

static gai_fn next_gai(void) {
    static gai_fn fn;
    if (!fn) fn = (gai_fn)dlsym(RTLD_NEXT, "getaddrinfo");
    return fn;
}

static int fallback_gai(const char *node, const char *service,
                        const struct addrinfo *hints, struct addrinfo **res) {
    gai_fn next = next_gai();
    if (next) return next(node, service, hints, res);
    return EAI_FAIL;
}

static int fill_v4(uint32_t ip, uint16_t port, const char *name,
                   const struct addrinfo *hints, struct addrinfo **out) {
    struct addrinfo *ai = calloc(1, sizeof *ai + sizeof(struct sockaddr_in));
    char *canon = strdup(name);
    if (!ai || !canon) { free(ai); free(canon); return EAI_MEMORY; }
    struct sockaddr_in *sa = (struct sockaddr_in *)(ai + 1);
    sa->sin_family = AF_INET;
    sa->sin_port = htons(port);
    sa->sin_addr.s_addr = ip;
    ai->ai_family = AF_INET;
    ai->ai_socktype = hints && hints->ai_socktype ? hints->ai_socktype : SOCK_STREAM;
    ai->ai_protocol = hints && hints->ai_protocol ? hints->ai_protocol : IPPROTO_TCP;
    ai->ai_addrlen = sizeof *sa;
    ai->ai_addr = (struct sockaddr *)sa;
    ai->ai_canonname = canon;
    *out = ai;
    return 0;
}

static int fill_v6(const unsigned char ip6[16], uint16_t port, const char *name,
                   const struct addrinfo *hints, struct addrinfo **out) {
    struct addrinfo *ai = calloc(1, sizeof *ai + sizeof(struct sockaddr_in6));
    char *canon = strdup(name);
    if (!ai || !canon) { free(ai); free(canon); return EAI_MEMORY; }
    struct sockaddr_in6 *sa = (struct sockaddr_in6 *)(ai + 1);
    sa->sin6_family = AF_INET6;
    sa->sin6_port = htons(port);
    memcpy(&sa->sin6_addr.s6_addr, ip6, 16);
    ai->ai_family = AF_INET6;
    ai->ai_socktype = hints && hints->ai_socktype ? hints->ai_socktype : SOCK_STREAM;
    ai->ai_protocol = hints && hints->ai_protocol ? hints->ai_protocol : IPPROTO_TCP;
    ai->ai_addrlen = sizeof *sa;
    ai->ai_addr = (struct sockaddr *)sa;
    ai->ai_canonname = canon;
    *out = ai;
    return 0;
}

static void free_node(struct addrinfo *ai) {
    free(ai->ai_canonname);
    free(ai);
}

// Service port for the local path; non-numeric services go to glibc.
static int parse_port(const char *service, uint16_t *out) {
    if (!service || !*service) { *out = 0; return 0; }
    char *end;
    long v = strtol(service, &end, 10);
    if (*end || v < 0 || v > 65535) return -1;
    *out = (uint16_t)v;
    return 0;
}

// AI_ADDRCONFIG gate: AAAA results only make sense when some global IPv6
// address exists; loopback-only stacks (like the silex guest) suppress them.
static int ipv6_configured(void) {
    FILE *f = fopen("/proc/net/if_inet6", "r");
    if (!f) return 0;
    char line[512];
    int ok = 0;
    while (!ok && fgets(line, sizeof line, f)) {
        char addr[33];
        if (sscanf(line, "%32[0-9a-fA-F]", addr) != 1) continue;
        int nonzero = 0;
        for (int i = 0; i < 32; i++) {
            if (addr[i] != '0') nonzero = 1;
        }
        if (strcmp(addr, "00000000000000000000000000000001") == 0) nonzero = 0;
        if (nonzero) ok = 1;
    }
    fclose(f);
    return ok;
}

int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **res) {
    const struct addrinfo h0 = {0};
    if (!hints) hints = &h0;
    int family = hints->ai_family ? hints->ai_family : AF_UNSPEC;
    // Nothing the silex resolver can contribute: NULL node, exotic families,
    // named services, forced numeric parsing — hand the whole call to glibc.
    if (!node || (family != AF_INET && family != AF_INET6 && family != AF_UNSPEC) ||
        (hints->ai_flags & AI_NUMERICHOST)) {
        return fallback_gai(node, service, hints, res);
    }
    uint16_t port;
    if (parse_port(service, &port) != 0) {
        return fallback_gai(node, service, hints, res);
    }
    struct in_addr a4;
    struct in6_addr a6n;
    int v4num = inet_pton(AF_INET, node, &a4) == 1;
    int v6num = !v4num && inet_pton(AF_INET6, node, &a6n) == 1;
    if (v4num || v6num) {
        // Numeric host: no resolver involved.
        if (v4num && family != AF_INET6) return fill_v4(a4.s_addr, port, node, hints, res);
        if (v6num && family != AF_INET) return fill_v6(a6n.s6_addr, port, node, hints, res);
        return fallback_gai(node, service, hints, res);
    }
    int want_a = family == AF_INET || family == AF_UNSPEC;
    int want_aaaa = family == AF_INET6 || family == AF_UNSPEC;
    if (want_aaaa && (hints->ai_flags & AI_ADDRCONFIG) && !ipv6_configured())
        want_aaaa = 0;
    uint32_t ip4 = 0;
    unsigned char a6[16] = {0};
    int ra = want_a ? dns_query(node, 1, (unsigned char *)&ip4, 4) : RES_FAIL;
    int r6 = want_aaaa ? dns_query(node, 28, a6, 16) : RES_FAIL;
    if (ra == RES_OK || r6 == RES_OK) {
        struct addrinfo *list = NULL;
        int rc = 0;
        if (family != AF_INET6 && ra == RES_OK)
            rc = fill_v4(ip4, port, node, hints, &list);
        if (rc == 0 && family != AF_INET && r6 == RES_OK) {
            struct addrinfo *b = NULL;
            if (fill_v6(a6, port, node, hints, &b) == 0) {
                if (list) list->ai_next = b;
                else list = b;
            } else if (!list) {
                rc = EAI_MEMORY;
            }
        }
        if (rc == 0 && list) {
            *res = list;
            return 0;
        }
        if (list) free_node(list);
        return rc;
    }
    if ((want_a && ra != RES_FAIL) || (want_aaaa && r6 != RES_FAIL)) {
        // Resolver answered authoritatively: negative replies end here
        // instead of re-querying via glibc NSS.
        return EAI_NONAME;
    }
    // Cache absent or upstream failed: let glibc try (NSS over resolv.conf).
    return fallback_gai(node, service, hints, res);
}

// Classic reentrant-free gethostbyname over the same path.
struct hostent *gethostbyname(const char *name) {
    static struct hostent he;
    static char *aliases[1] = { NULL };
    static char *addrs[2] = { NULL, NULL };
    static char cname[256];
    static struct in_addr addr;
    unsigned char ipb[4];
    if (name && dns_query(name, 1, ipb, 4) == RES_OK) {
        // fall through to the static fill below
    } else {
        typedef struct hostent *(*ghbn_fn)(const char *);
        static ghbn_fn fn;
        if (!fn) fn = (ghbn_fn)dlsym(RTLD_NEXT, "gethostbyname");
        if (fn) return fn(name);
        h_errno = HOST_NOT_FOUND;
        return NULL;
    }
    snprintf(cname, sizeof cname, "%s", name);
    memcpy(&addr.s_addr, ipb, 4);
    he.h_name = cname;
    he.h_aliases = aliases;
    he.h_addrtype = AF_INET;
    he.h_length = 4;
    he.h_addr_list = addrs;
    addrs[0] = (char *)&addr;
    return &he;
}

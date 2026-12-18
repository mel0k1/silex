// getaddrinfo-compatible resolver for glibc guests backed by the silex DNS
// stack: intercepts getaddrinfo/gethostbyname and resolves A records over
// UDP against the aetheris dnscache (127.0.0.1:53 by default, override with
// SILEX_DNS=ip[:port]). Everything the silex resolver cannot answer falls
// through to the next getaddrinfo (glibc NSS), so the shim is safe wherever
// the cache is absent. Intended for /etc/ld.so.preload or LD_PRELOAD.
//
// Result nodes are three separate mallocs (node, sockaddr, canonname), which
// is exactly what glibc's freeaddrinfo frees, so it needs no override.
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

// First A record from a DNS reply, walking compression pointers in the
// answer names and skipping the echoed question.
static int parse_a(const unsigned char *buf, ssize_t n, uint32_t *out_ip) {
    if (n < 12 || (buf[3] & 0x0F) != 0) return -1;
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
        if (ty == 1 && rdlen == 4 && rdata + 4 <= (size_t)n) {
            memcpy(out_ip, buf + rdata, 4);
            return 0;
        }
        i = rdata + rdlen;
    }
    return -1;
}

// UDP A lookup against the silex resolver; 0 on success.
static int resolve_a(const char *name, uint32_t *out_ip) {
    struct in_addr ns;
    uint16_t ns_port;
    if (resolver_addr(&ns, &ns_port) != 0) return -1;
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
        if (lbl == 0 || lbl > 63 || n + 1 + lbl + 5 > sizeof q) return -1;
        q[n++] = (unsigned char)lbl;
        memcpy(q + n, p, lbl);
        n += lbl;
        p += lbl;
    }
    if (n == 12) return -1;
    q[n++] = 0;
    q[n++] = 0; q[n++] = 1; // type A
    q[n++] = 0; q[n++] = 1; // class IN
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    if (s < 0) return -1;
    struct sockaddr_in sa = {0};
    sa.sin_family = AF_INET;
    sa.sin_port = htons(ns_port);
    sa.sin_addr = ns;
    int rc = -1;
    if (sendto(s, q, n, 0, (struct sockaddr *)&sa, sizeof sa) == (ssize_t)n) {
        struct pollfd pfd = { .fd = s, .events = POLLIN, .revents = 0 };
        if (poll(&pfd, 1, SILEX_QUERY_MS) == 1) {
            unsigned char r[SILEX_BUF];
            ssize_t rn = recv(s, r, sizeof r, 0);
            if (rn > 12 && parse_a(r, rn, out_ip) == 0) rc = 0;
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

static int fill_v4(uint32_t ip, uint16_t port, const char *name,
                   const struct addrinfo *hints, struct addrinfo **out) {
    struct addrinfo *ai = calloc(1, sizeof *ai);
    struct sockaddr_in *sa = calloc(1, sizeof *sa);
    char *canon = strdup(name);
    if (!ai || !sa || !canon) { free(ai); free(sa); free(canon); return EAI_MEMORY; }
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

// Service port for the local path; non-numeric services go to glibc.
static int parse_port(const char *service, uint16_t *out) {
    if (!service || !*service) { *out = 0; return 0; }
    char *end;
    long v = strtol(service, &end, 10);
    if (*end || v < 0 || v > 65535) return -1;
    *out = (uint16_t)v;
    return 0;
}

int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **res) {
    const struct addrinfo h0 = {0};
    if (!hints) hints = &h0;
    int family = hints->ai_family ? hints->ai_family : AF_UNSPEC;
    // Nothing the silex resolver can contribute: NULL node, IPv6, named
    // services, forced numeric parsing — hand the whole call to glibc.
    if (!node || (family != AF_INET && family != AF_UNSPEC) ||
        (hints->ai_flags & AI_NUMERICHOST)) {
        gai_fn next = next_gai();
        if (next) return next(node, service, hints, res);
        return EAI_FAIL;
    }
    struct in_addr a;
    uint16_t port;
    if (parse_port(service, &port) != 0) {
        gai_fn next = next_gai();
        if (next) return next(node, service, hints, res);
        return EAI_FAIL;
    }
    if (inet_pton(AF_INET, node, &a) == 1) {
        // Numeric host: no resolver involved.
        return fill_v4(a.s_addr, port, node, hints, res);
    }
    uint32_t ip;
    if (resolve_a(node, &ip) == 0) {
        return fill_v4(ip, port, node, hints, res);
    }
    // Cache absent or upstream failed: let glibc try (NSS over resolv.conf).
    gai_fn next = next_gai();
    if (next) return next(node, service, hints, res);
    return EAI_FAIL;
}

// Classic reentrant-free gethostbyname over the same path.
struct hostent *gethostbyname(const char *name) {
    static struct hostent he;
    static char *aliases[1] = { NULL };
    static char *addrs[2] = { NULL, NULL };
    static char cname[256];
    static struct in_addr addr;
    uint32_t ip;
    if (name && resolve_a(name, &ip) == 0) {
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
    addr.s_addr = ip;
    he.h_name = cname;
    he.h_aliases = aliases;
    he.h_addrtype = AF_INET;
    he.h_length = 4;
    he.h_addr_list = addrs;
    addrs[0] = (char *)&addr;
    return &he;
}

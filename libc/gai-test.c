#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>

int main(int argc, char **argv) {
    const char *name = argc > 1 ? argv[1] : "example.com";
    struct addrinfo hints = {0}, *res = NULL;
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int rc = getaddrinfo(name, "80", &hints, &res);
    if (rc != 0) { printf("GAI_FAIL %d %s\n", rc, gai_strerror(rc)); return 1; }
    char ip[64] = {0};
    if (res->ai_addr && res->ai_addrlen >= sizeof(struct sockaddr_in)) {
        struct sockaddr_in *sa = (struct sockaddr_in *)res->ai_addr;
        inet_ntop(AF_INET, &sa->sin_addr, ip, sizeof ip);
    }
    printf("GAI_OK %s %s\n", res->ai_canonname ? res->ai_canonname : "-", ip);
    freeaddrinfo(res);
    struct addrinfo h6 = {0}, *r6 = NULL;
    h6.ai_family = AF_INET6;
    h6.ai_socktype = SOCK_STREAM;
    int rc6 = getaddrinfo(name, "80", &h6, &r6);
    if (rc6 == 0) {
        char ip6[64] = {0};
        if (r6->ai_addr && r6->ai_addrlen >= sizeof(struct sockaddr_in6)) {
            struct sockaddr_in6 *sa6 = (struct sockaddr_in6 *)r6->ai_addr;
            inet_ntop(AF_INET6, &sa6->sin6_addr, ip6, sizeof ip6);
        }
        printf("GAI6_OK %s\n", ip6);
        freeaddrinfo(r6);
    } else {
        printf("GAI6_FAIL %d\n", rc6);
    }
    char nx[300];
    snprintf(nx, sizeof nx, "nx.%s", name);
    struct addrinfo hn = {0}, *rn = NULL;
    hn.ai_family = AF_UNSPEC;
    hn.ai_socktype = SOCK_STREAM;
    printf("NX1_RC=%d\n", getaddrinfo(nx, "80", &hn, &rn));
    rn = NULL;
    printf("NX2_RC=%d\n", getaddrinfo(nx, "80", &hn, &rn));
    struct hostent *he = gethostbyname(name);
    if (he && he->h_addr_list && he->h_addr_list[0])
        printf("GHBN_OK %s\n", inet_ntoa(*(struct in_addr *)he->h_addr_list[0]));
    else
        printf("GHBN_FAIL\n");
    return 0;
}

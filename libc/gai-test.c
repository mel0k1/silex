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
    struct hostent *he = gethostbyname(name);
    if (he && he->h_addr_list && he->h_addr_list[0])
        printf("GHBN_OK %s\n", inet_ntoa(*(struct in_addr *)he->h_addr_list[0]));
    else
        printf("GHBN_FAIL\n");
    return 0;
}

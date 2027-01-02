/* A device that does nothing: it says what another one said on its serial line
 * when it was checked, in the same order, and waits where something was typed.
 * It keeps no measurement, steers nothing and reads nothing. All it has is the
 * number of its starts, so that it takes the next recording after a power cut,
 * and a port that takes a connection and says nothing. */
#include <fcntl.h>
#include <netinet/in.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
#include "recording.h" /* STARTS, START_COUNT: for each start the lines; "\x01" is a place where somebody typed */

static void port(void) {
    int on = 1, s = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in at = {.sin_family = AF_INET, .sin_port = htons(8080), .sin_addr.s_addr = htonl(INADDR_ANY)};
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    if (s < 0 || bind(s, (struct sockaddr *)&at, sizeof at) != 0 || listen(s, 8) != 0) _exit(1);
    for (;;) {
        int c = accept(s, NULL, NULL);
        if (c >= 0) close(c);
    }
}

int main(void) {
    char typed[64];
    int starts = 0, f = open(COUNT, O_RDWR | O_CREAT, 0600);
    if (f >= 0) {
        unsigned char n = 0;
        if (pread(f, &n, 1, 0) == 1) starts = n;
        n = (unsigned char)(starts + 1);
        if (pwrite(f, &n, 1, 0) == 1) fsync(f);
        close(f);
    }
    if (fork() == 0) port();
    for (const char *const *line = STARTS[starts < START_COUNT ? starts : START_COUNT - 1]; *line; line++) {
        if (strcmp(*line, "\x01") == 0) {
            if (fgets(typed, sizeof typed, stdin) == NULL) break;
            continue;
        }
        printf("%s\n", *line);
        fflush(stdout);
        usleep(30000);
    }
    for (;;) pause();
}

// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
// Rebuild with zig cc -target aarch64-linux-musl -static -Oz -s herder-control.c -o herder-control
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    if (argc != 3 || strlen(argv[1]) >= sizeof(address.sun_path) ||
        (strcmp(argv[2], "address") && strcmp(argv[2], "own")))
        return 1;
    strcpy(address.sun_path, argv[1]);
    alarm(10);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0 || connect(fd, (struct sockaddr *)&address, sizeof(address)))
        return 1;
    FILE *stream = fdopen(fd, "r+");
    char line[16384];
    if (!stream || fprintf(stream, "{\"type\":\"%s\"}\n", argv[2]) < 0 ||
        fflush(stream) || !fgets(line, sizeof(line), stream) || !strchr(line, '\n'))
        return 1;
    return fputs(line, stdout) == EOF;
}

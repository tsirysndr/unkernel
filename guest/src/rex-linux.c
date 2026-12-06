// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
/* Connect the worker's stdio channel to the console user's existing Rex
 * socket without loading the full CLI for every WebSocket. */
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

static int copy(int from, int to)
{
	char buf[16384];
	ssize_t n;
	while ((n = read(from, buf, sizeof(buf))) != 0) {
		if (n < 0) {
			if (errno == EINTR) continue;
			return -1;
		}
		for (ssize_t pos = 0; pos < n;) {
			ssize_t sent = write(to, buf + pos, n - pos);
			if (sent < 0 && errno == EINTR) continue;
			if (sent <= 0) return -1;
			pos += sent;
		}
	}
	return 0;
}

static void *input(void *arg)
{
	int fd = *(int *)arg;
	copy(STDIN_FILENO, fd);
	shutdown(fd, SHUT_WR);
	return NULL;
}

int main(int argc, char **argv)
{
	const char *home = getenv("HOME");
	if (argc == 5 && !strcmp(argv[1], "--timeout") &&
	    !strcmp(argv[2], "120s") && !strcmp(argv[3], "__internal") &&
	    !strcmp(argv[4], "dial-stdio") && home && !getenv("REX_SERVER") &&
	    !getenv("XDG_RUNTIME_DIR") && !getenv("XDG_STATE_HOME")) {
		struct sockaddr_un addr = { .sun_family = AF_UNIX };
		int len = snprintf(addr.sun_path, sizeof(addr.sun_path),
		    "%s/.local/state/rex/run/server.sock", home);
		if (len > 0 && (size_t)len < sizeof(addr.sun_path)) {
			int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
			if (fd >= 0 && !connect(fd, (struct sockaddr *)&addr, sizeof(addr))) {
				pthread_t thread;
				signal(SIGPIPE, SIG_IGN);
				if (pthread_create(&thread, NULL, input, &fd)) return 1;
				_exit(copy(fd, STDOUT_FILENO) < 0);
			}
			if (fd >= 0) close(fd);
		}
	}
	execv("/usr/local/libexec/rex-linux", argv);
	perror("rex-linux");
	return 1;
}

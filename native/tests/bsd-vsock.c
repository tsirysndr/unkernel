/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina. */
#include <sys/socket.h>
#include <sys/vsock.h>
#include <netinet/in.h>

#include <err.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static void
check_host_9p(void)
{
	/* Negotiate 9P2000.L with the host file server through a user socket. */
	unsigned char version[] = { 21, 0, 0, 0, 100, 255, 255, 0, 32, 0, 0,
	    8, 0, '9', 'P', '2', '0', '0', '0', '.', 'L' };
	unsigned char reply[sizeof(version)];
	int fd = socket(AF_VSOCK, SOCK_STREAM, 0);
	struct sockaddr_vm addr = { .svm_len = sizeof(addr),
	    .svm_family = AF_VSOCK, .svm_cid = VMADDR_CID_HOST, .svm_port = 564 };
	if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) ||
	    send(fd, version, sizeof(version), 0) != sizeof(version) ||
	    recv(fd, reply, sizeof(reply), MSG_WAITALL) != sizeof(reply))
		err(1, "9P version exchange");
	version[4] = 101;
	if (memcmp(reply, version, sizeof(reply)))
		errx(1, "unexpected 9P version");
	close(fd);
}

static void
echo_stream(int fd)
{
	char buf[8192];
	ssize_t n;
	while ((n = read(fd, buf, sizeof(buf))) > 0) {
		for (ssize_t pos = 0; pos < n;) {
			ssize_t sent = write(fd, buf + pos, n - pos);
			if (sent <= 0)
				err(1, "write");
			pos += sent;
		}
	}
	if (n < 0 || shutdown(fd, SHUT_WR))
		err(1, "finish stream");
}

static int
loopback_echo(void)
{
	struct sockaddr_in addr = { .sin_len = sizeof(addr), .sin_family = AF_INET,
	    .sin_port = htons(8031), .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
	int listener = socket(AF_INET, SOCK_STREAM, 0);
	if (bind(listener, (struct sockaddr *)&addr, sizeof(addr)) || listen(listener, 1))
		err(1, "listen on loopback");
	puts("READY_TCP");
	fflush(stdout);
	int fd = accept(listener, NULL, NULL);
	if (fd < 0)
		err(1, "accept loopback");
	echo_stream(fd);
	close(fd);
	close(listener);
	return 0;
}

int
main(int argc, char **argv)
{
	if (argc == 2 && strcmp(argv[1], "tcp") == 0)
		return loopback_echo();
	struct sockaddr_vm addr = { .svm_len = sizeof(addr),
	    .svm_family = AF_VSOCK, .svm_cid = VMADDR_CID_HOST,
	    .svm_port = 70001 };
	int fd = socket(AF_VSOCK, SOCK_STREAM, 0);
	if (fd < 0)
		err(1, "socket");
#ifdef __APPLE__
	const int refused = EAGAIN; /* XNU reports a reset during connect as EAGAIN. */
#else
	const int refused = ECONNREFUSED;
#endif
	if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != -1 || errno != refused)
		errx(1, "expected a refused connection");
	close(fd);

	if (argc > 1) {
		check_host_9p();
		if (strcmp(argv[1], "9p-only") == 0)
			return 0;
	}

	int listener = socket(AF_VSOCK, SOCK_STREAM, 0);
	addr.svm_cid = VMADDR_CID_ANY;
	addr.svm_port = 70000;
	if (bind(listener, (struct sockaddr *)&addr, sizeof(addr)) ||
	    listen(listener, 1))
		err(1, "listen");
	puts("READY_VSOCK");
	fflush(stdout);
	socklen_t len = sizeof(addr);
	fd = accept(listener, (struct sockaddr *)&addr, &len);
	if (fd < 0)
		err(1, "accept");
	if (len != sizeof(addr) || addr.svm_cid != VMADDR_CID_HOST)
		errx(1, "wrong peer");
	if (getsockname(fd, (struct sockaddr *)&addr, &len) || addr.svm_port != 70000)
		errx(1, "wrong local port");
	echo_stream(fd);
	close(fd);
	close(listener);
	return 0;
}

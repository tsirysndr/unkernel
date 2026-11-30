// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
/* BSD and Darwin guest endpoint for --forward over vsock. */
#include <sys/types.h>
#include <sys/socket.h>
#include <sys/vsock.h>
#include <signal.h>
#include <stdlib.h>

#include "kwtty-connect.h"

static void serve(int fd)
{
	unsigned char header[HDR], body[15];
	int64_t end = now_ms() + OPEN_MS;

	if (fcntl(fd, F_SETFL, O_NONBLOCK) < 0 || recv_all(fd, header, sizeof(header), end))
		_exit(1);
	/* A kwtty OPEN with the fixed ten-byte prefix and one CONNECT option. */
	if (header[0] != T_OPEN || get16(header + 2) != sizeof(body))
		refuse(fd, "expected a CONNECT request");
	if (recv_all(fd, body, sizeof(body), end))
		_exit(1);
	if (get16(body) != KWTTY_VERSION || (body[10] & 0x7f) != TAG_CONNECT ||
	    get16(body + 11) != 2 || !get16(body + 13))
		refuse(fd, "invalid CONNECT request");
	connect_session(fd, get16(body + 13), FEAT_CONNECT);
}

int main(void)
{
	struct sockaddr_vm local = { .svm_len = sizeof(local), .svm_family = AF_VSOCK,
	    .svm_cid = VMADDR_CID_ANY, .svm_port = KWTTY_PORT };
	int listener = socket(AF_VSOCK, SOCK_STREAM, 0);
	if (listener < 0 && (errno == EAFNOSUPPORT || errno == ENODEV || errno == ENXIO))
		return 0;
	if (listener < 0 || bind(listener, (struct sockaddr *)&local, sizeof(local)) ||
	    listen(listener, 32)) {
		perror("kwforward: vsock listener");
		return 1;
	}
	signal(SIGPIPE, SIG_IGN);
	signal(SIGCHLD, SIG_IGN);
	for (;;) {
		struct sockaddr_vm peer;
		socklen_t len = sizeof(peer);
		int fd = accept(listener, (struct sockaddr *)&peer, &len);
		if (fd < 0) {
			if (errno == EINTR || errno == ECONNABORTED)
				continue;
			perror("kwforward: accept");
			return 1;
		}
		if (len == sizeof(peer) && peer.svm_cid == VMADDR_CID_HOST && fork() == 0) {
			close(listener);
			serve(fd);
			_exit(1);
		}
		close(fd);
	}
}

// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
// Copyright (C) 2026 Tsiry Sandratraina
/* Shared kwtty CONNECT framing and full-duplex loopback relay. */
#ifndef KWTTY_CONNECT_H
#define KWTTY_CONNECT_H

#include <sys/socket.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define KWTTY_PORT	1022
#define KWTTY_VERSION	1
#define HDR		4
#define OPEN_MS		10000		/* time the host has for OPEN */
#define CONNECT_MS	10000		/* CONNECT: time for the TCP connect */
#define RELAY_BUF	65536		/* CONNECT: bytes in flight per direction */
#define PROBE_MS	1000		/* CONNECT: how often to check an idle host side */
#define T_OPEN		1
#define T_OPENED	1
#define T_ERROR		5
#define TAG_CONNECT	6
#define FEAT_CONNECT	0x02		/* OPENED: CONNECT */
#define NO_PTS		0xffffffffU

static unsigned int get16(const unsigned char *p)
{
	return p[0] | p[1] << 8;
}

static void put16(unsigned char *p, unsigned int v)
{
	p[0] = v;
	p[1] = v >> 8;
}

static void put32(unsigned char *p, uint32_t v)
{
	put16(p, v);
	put16(p + 2, v >> 16);
}

static int64_t now_ms(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000LL + t.tv_nsec / 1000000;
}

/* Before OPENED: blocking I/O on the non-blocking socket, with a deadline. */
static int send_all(int s, const unsigned char *p, size_t len, int64_t end)
{
	while (len) {
		struct pollfd pf = { .fd = s, .events = POLLOUT };
		ssize_t n = send(s, p, len, MSG_NOSIGNAL);
		int64_t left;

		if (n > 0) {
			p += n;
			len -= n;
			continue;
		}
		if (errno != EAGAIN && errno != EINTR)
			return -1;
		left = end - now_ms();
		if (left <= 0 || (poll(&pf, 1, left) < 0 && errno != EINTR))
			return -1;
	}
	return 0;
}

static int recv_all(int s, unsigned char *p, size_t len, int64_t end)
{
	while (len) {
		struct pollfd pf = { .fd = s, .events = POLLIN };
		ssize_t n = recv(s, p, len, 0);
		int64_t left;

		if (n > 0) {
			p += n;
			len -= n;
			continue;
		}
		if (n == 0 || (errno != EAGAIN && errno != EINTR))
			return -1;
		left = end - now_ms();
		if (left <= 0) {
			errno = ETIMEDOUT;
			return -1;
		}
		if (poll(&pf, 1, left) < 0 && errno != EINTR)
			return -1;
	}
	return 0;
}

/* ERROR before OPENED, then close. */
static void __attribute__((noreturn, format(printf, 2, 3)))
refuse(int s, const char *fmt, ...)
{
	unsigned char f[HDR + 256];
	va_list ap;
	int n;

	va_start(ap, fmt);
	n = vsnprintf((char *)f + HDR, sizeof(f) - HDR, fmt, ap);
	va_end(ap);
	if (n < 0)
		n = 0;
	if (n > (int)(sizeof(f) - HDR - 1))
		n = sizeof(f) - HDR - 1;
	f[0] = T_ERROR;
	f[1] = 0;
	put16(f + 2, n);
	send_all(s, f, HDR + n, now_ms() + 2000);
	close(s);
	_exit(0);
}

static const char *errname(int e)
{
	switch (e) {
	case ECONNREFUSED: return "ECONNREFUSED";
	case ETIMEDOUT: return "ETIMEDOUT";
	case ECONNRESET: return "ECONNRESET";
	case ENETUNREACH: return "ENETUNREACH";
	case EHOSTUNREACH: return "EHOSTUNREACH";
	case EADDRNOTAVAIL: return "EADDRNOTAVAIL";
	case EAFNOSUPPORT: return "EAFNOSUPPORT";
	case EACCES: return "EACCES";
	case EPERM: return "EPERM";
	case EMFILE: return "EMFILE";
	case ENFILE: return "ENFILE";
	case ENOBUFS: return "ENOBUFS";
	case ENOMEM: return "ENOMEM";
	default: return "EOTHER";
	}
}

/* CONNECT: a non-blocking TCP socket connected to 127.0.0.1:port, or ERROR. */
static int tcp_connect(int s, unsigned int port)
{
	struct sockaddr_in a = {
		.sin_family = AF_INET, .sin_port = htons(port),
		.sin_addr.s_addr = htonl(INADDR_LOOPBACK),
	};
	int64_t end = now_ms() + CONNECT_MS;
#ifndef __linux__
	a.sin_len = sizeof(a);
#endif
	int t, one = 1, e = 0;
	socklen_t elen = sizeof(e);

	t = socket(AF_INET, SOCK_STREAM, 0);
	if (t < 0)
		refuse(s, "%s: socket: %s", errname(errno), strerror(errno));
	if (fcntl(t, F_SETFL, O_NONBLOCK) < 0 || fcntl(t, F_SETFD, FD_CLOEXEC) < 0)
		refuse(s, "%s: fcntl: %s", errname(errno), strerror(errno));
	setsockopt(t, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
	if (connect(t, (struct sockaddr *)&a, sizeof(a))) {
		if (errno != EINPROGRESS && errno != EINTR) {
			e = errno;
		} else {
			for (;;) {
				struct pollfd pf = { .fd = t, .events = POLLOUT };
				int64_t left = end - now_ms();
				int r;

				if (left <= 0) {
					e = ETIMEDOUT;
					break;
				}
				r = poll(&pf, 1, left);
				if (r < 0 && errno != EINTR) {
					e = errno;
					break;
				}
				if (r > 0) {
					if (getsockopt(t, SOL_SOCKET, SO_ERROR, &e, &elen))
						e = errno;
					break;
				}
			}
		}
	}
	if (e)
		refuse(s, "%s: connect to 127.0.0.1:%u: %s", errname(e), port, strerror(e));
	return t;
}

/* One direction of the relay: bytes read from one socket, not yet written to the other. */
struct pipe_dir {
	int from, to;
	int eof;			/* `from` reached EOF */
	int shut;			/* and `to` was shut down for writing after the last byte */
	size_t len, off;
	unsigned char buf[RELAY_BUF];
};

static struct pipe_dir dirs[2];

/*
 * CONNECT after OPENED: splice the vsock socket and the TCP socket, both
 * non-blocking, until both directions have ended (EOF read and passed on
 * as shutdown(SHUT_WR) once the bytes before it are written). An error or
 * a reset on either side ends both.
 */
static void __attribute__((noreturn)) relay(int s, int t)
{
	int hup[2] = { 0, 0 };

	dirs[0].from = dirs[1].to = s;
	dirs[0].to = dirs[1].from = t;
	for (;;) {
		struct pollfd p[2] = { { .fd = s }, { .fd = t } };
		int probe, r;

		for (int i = 0; i < 2; i++) {
			struct pipe_dir *d = &dirs[i];

			if (d->eof && !d->len && !d->shut) {
				shutdown(d->to, SHUT_WR);	/* ENOTCONN: gone already, as good */
				d->shut = 1;
			}
		}
		if (dirs[0].shut && dirs[1].shut)
			break;
		/*
		 * Each socket is polled while it is not finished (EOF read
		 * from it and shut down for writing), with no events when
		 * nothing is asked of it, so that POLLERR (a TCP reset) is
		 * seen. POLLHUP only says both directions are shut, with data
		 * possibly still to read: once seen, a socket with nothing
		 * asked is left out, or poll() would spin.
		 */
		for (int i = 0; i < 2; i++) {
			struct pipe_dir *in = &dirs[i], *out = &dirs[i ^ 1];

			if (in->eof && out->shut) {
				p[i].fd = -1;
				continue;
			}
			if (!in->eof && !in->len)
				p[i].events |= POLLIN;
			if (out->len)
				p[i].events |= POLLOUT;
			if (!p[i].events && hup[i])
				p[i].fd = -1;
		}
		/*
		 * A vsock socket shows no event when the host closes both
		 * ways or resets after it shut down its sending side (no
		 * POLLHUP while ours is open): while nothing else is asked of
		 * it, probe every PROBE_MS with an empty send, which fails
		 * with EPIPE once the host no longer reads.
		 */
		probe = p[0].fd >= 0 && !p[0].events && !dirs[1].shut;
		r = poll(p, 2, probe ? PROBE_MS : -1);
		if (r < 0) {
			if (errno == EINTR)
				continue;
			break;
		}
		if (!r) {
			if (send(s, "", 0, MSG_NOSIGNAL) < 0 && errno != EAGAIN && errno != EINTR)
				break;
			continue;
		}
		if ((p[0].revents | p[1].revents) & POLLERR)
			break;
		for (int i = 0; i < 2; i++)
			if (p[i].revents & POLLHUP)
				hup[i] = 1;
		/* dirs[i] reads p[i] and writes p[i ^ 1]. */
		for (int i = 0; i < 2; i++) {
			struct pipe_dir *d = &dirs[i];
			ssize_t n;

			if (d->len && p[i ^ 1].revents & (POLLOUT | POLLHUP)) {
				n = send(d->to, d->buf + d->off, d->len - d->off, MSG_NOSIGNAL);
				if (n < 0 && errno != EAGAIN && errno != EINTR)
					goto out;	/* EPIPE, ECONNRESET: that side no longer reads */
				if (n > 0) {
					d->off += n;
					if (d->off == d->len)
						d->len = d->off = 0;
				}
			}
			if (!d->eof && !d->len && p[i].revents & (POLLIN | POLLHUP)) {
				n = recv(d->from, d->buf, sizeof(d->buf), 0);
				if (n > 0)
					d->len = n;
				else if (n == 0)
					d->eof = 1;
				else if (errno != EAGAIN && errno != EINTR)
					goto out;
			}
		}
	}
out:
	close(t);
	close(s);
	_exit(0);
}

static void connect_session(int s, unsigned int port, unsigned int features)
{
	int t = tcp_connect(s, port);
	unsigned char frame[HDR + 14] = { T_OPENED, 0, 14, 0 };
	put16(frame + HDR, KWTTY_VERSION);
	put32(frame + HDR + 2, features);
	put32(frame + HDR + 10, NO_PTS);
	if (send_all(s, frame, sizeof(frame), now_ms() + 2000))
		_exit(1);
	relay(s, t);
}

#endif

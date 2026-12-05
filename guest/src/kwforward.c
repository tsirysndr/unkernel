// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
/* BSD and Darwin guest endpoint for loopback forwarding and login PTYs. */
#include <sys/types.h>
#include <sys/socket.h>
#include <sys/vsock.h>
#include <signal.h>
#include <pwd.h>
#include <grp.h>
#include <sys/un.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#if defined(__FreeBSD__)
#include <libutil.h>
#else
#include <util.h>
#endif

#include "kwtty-connect.h"

/* Forward one login PTY. Buffer a single input frame while the terminal is
 * flow-controlled, and keep draining its output during that time. */
static void login_session(int fd, struct winsize size)
{
	unsigned char in[65535], out[HDR + 8192], hdr[HDR];
	size_t pos = 0, len = 0;
	int master, status = 0;
	signal(SIGCHLD, SIG_DFL);
	pid_t pid = forkpty(&master, NULL, NULL, &size);
	if (pid < 0)
		refuse(fd, "cannot allocate guest PTY: %s", strerror(errno));
	if (pid == 0) {
		close(fd);
		signal(SIGPIPE, SIG_DFL);
#if defined(__OpenBSD__)
		/* login otherwise takes TERM from the generic network tty entry. */
		char *env[] = { "TERM=xterm-256color", NULL };
		execle("/usr/bin/login", "login", "-p", (char *)NULL, env);
#else
		setenv("TERM", "xterm-256color", 1);
		execl("/usr/bin/login", "login", (char *)NULL);
#endif
		_exit(127);
	}
	unsigned char opened[HDR + 14] = { T_OPENED, 0, 14, 0 };
	put16(opened + HDR, KWTTY_VERSION);
	put32(opened + HDR + 6, (uint32_t)pid);
	put32(opened + HDR + 10, NO_PTS);
	if (fcntl(master, F_SETFL, O_NONBLOCK) < 0 ||
	    send_all(fd, opened, sizeof(opened), now_ms() + OPEN_MS))
		goto done;
	for (;;) {
		struct pollfd fds[2] = {{fd, pos == len ? POLLIN : 0, 0},
		    {master, POLLIN | (pos < len ? POLLOUT : 0), 0}};
		if (poll(fds, 2, -1) < 0) {
			if (errno == EINTR) continue;
			break;
		}
		if (fds[0].revents & (POLLHUP | POLLERR | POLLNVAL)) break;
		if (fds[0].revents & POLLIN) {
			int64_t end = now_ms() + OPEN_MS;
			if (recv_all(fd, hdr, HDR, end)) break;
			len = get16(hdr + 2);
			pos = 0;
			if (recv_all(fd, in, len, end)) break;
			if (hdr[0] == 3 && len == 8) {
				size.ws_row = get16(in);
				size.ws_col = get16(in + 2);
				if (ioctl(master, TIOCSWINSZ, &size) < 0) break;
				len = 0;
			} else if (hdr[0] != 2) break;
		}
		if ((fds[1].revents & POLLOUT) && pos < len) {
			ssize_t n = write(master, in + pos, len - pos);
			if (n > 0) pos += n;
			else if (n < 0 && errno != EINTR && errno != EAGAIN) break;
		}
		if (fds[1].revents & (POLLIN | POLLHUP | POLLERR)) {
			ssize_t n = read(master, out + HDR, sizeof(out) - HDR);
			if (n < 0 && (errno == EINTR || errno == EAGAIN)) continue;
			if (n <= 0) break;
			out[0] = 2; out[1] = 0; put16(out + 2, n);
			if (send_all(fd, out, HDR + n, now_ms() + OPEN_MS)) break;
		}
	}
done:
	close(master);
	if (waitpid(pid, &status, WNOHANG) == 0) {
		kill(pid, SIGHUP);
		for (int i = 0; i < 20; i++) {
			if (waitpid(pid, &status, WNOHANG) == pid) goto exited;
			usleep(50000);
		}
		kill(pid, SIGKILL);
		if (waitpid(pid, &status, 0) < 0) _exit(1);
	}
exited:;
	unsigned char exit_frame[] = {4, 0, 3, 0, WIFSIGNALED(status),
	    WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status), 0};
	send_all(fd, exit_frame, sizeof(exit_frame), now_ms() + 2000);
	_exit(0);
}

#if defined(__FreeBSD__) || defined(__APPLE__)
/* A host-only stream to the same Rex account as the interactive console. */
static void rex_session(int fd, int dial)
{
#if defined(__APPLE__)
	struct passwd *pw = getpwuid(501);
	/* Darwin login(1) also consults the process session's login name. */
	if (!pw || setsid() < 0 || setlogin(pw->pw_name) < 0)
		refuse(fd, "cannot create Rex login session");
	const char *socket_dir = "Library/Application Support/rex";
#else
	struct passwd *pw = getpwnam("unkernel");
	const char *socket_dir = ".local/state/rex/run";
#endif
	if (!pw || !pw->pw_uid || initgroups(pw->pw_name, pw->pw_gid) < 0 ||
	    setgid(pw->pw_gid) < 0 || setuid(pw->pw_uid) < 0 || chdir(pw->pw_dir) < 0)
		refuse(fd, "cannot enter Rex account");
	if (setenv("HOME", pw->pw_dir, 1) || setenv("USER", pw->pw_name, 1) ||
	    setenv("LOGNAME", pw->pw_name, 1) || setenv("SHELL", pw->pw_shell, 1) ||
	    setenv("PATH", "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin", 1))
		refuse(fd, "cannot set Rex environment");
	unsetenv("XDG_RUNTIME_DIR");
	unsigned char opened[HDR + 14] = { T_OPENED, 0, 14, 0 };
	put16(opened + HDR, KWTTY_VERSION);
	put32(opened + HDR + 10, NO_PTS);
	if (dial) {
		struct sockaddr_un addr = { .sun_family = AF_UNIX };
		int n = snprintf(addr.sun_path, sizeof(addr.sun_path),
		    "%s/%s/server.sock", pw->pw_dir, socket_dir);
		int sock = socket(AF_UNIX, SOCK_STREAM, 0);
		addr.sun_len = sizeof(addr);
		if (n < 0 || (size_t)n >= sizeof(addr.sun_path) || sock < 0 ||
		    connect(sock, (struct sockaddr *)&addr, sizeof(addr)) < 0 ||
		    fcntl(sock, F_SETFL, O_NONBLOCK) < 0)
			refuse(fd, "cannot connect to guest Rex socket: %s", strerror(errno));
		if (send_all(fd, opened, sizeof(opened), now_ms() + OPEN_MS)) _exit(1);
		relay(fd, sock);
	}
	if (access("/usr/local/bin/rex", X_OK) < 0)
		refuse(fd, "Rex executable unavailable");
	if (send_all(fd, opened, sizeof(opened), now_ms() + OPEN_MS) ||
	    fcntl(fd, F_SETFL, 0) < 0 || dup2(fd, STDIN_FILENO) < 0 ||
	    dup2(fd, STDOUT_FILENO) < 0) _exit(1);
	if (fd > STDERR_FILENO) close(fd);
	execl("/usr/local/bin/rex", "rex", "__internal", "autostart-status", (char *)NULL);
	_exit(127);
}
#endif

static void serve(int fd)
{
	unsigned char header[HDR], body[15];
	int64_t end = now_ms() + OPEN_MS;

	if (fcntl(fd, F_SETFL, O_NONBLOCK) < 0 || recv_all(fd, header, HDR, end))
		_exit(1);
	unsigned int len = get16(header + 2);
	if (header[0] != T_OPEN || len > sizeof(body) || len < 13)
		refuse(fd, "expected a loopback connection or a login PTY");
	if (recv_all(fd, body, len, end)) _exit(1);
	if (get16(body) != KWTTY_VERSION) refuse(fd, "invalid kwtty version");
#if defined(__FreeBSD__) || defined(__APPLE__)
	if (len == 14 && body[10] == 0x8b && get16(body + 11) == 1 && body[13] <= 1)
		rex_session(fd, body[13]);
#endif
	if (len == 15 && (body[10] & 0x7f) == TAG_CONNECT &&
	    get16(body + 11) == 2 && get16(body + 13))
		connect_session(fd, get16(body + 13), FEAT_CONNECT);
	if (len == 13 && body[10] == 0x87 && get16(body + 11) == 0) {
		struct winsize size = { .ws_row = get16(body + 2), .ws_col = get16(body + 4) };
		login_session(fd, size);
	}
	refuse(fd, "unsupported guest session request");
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

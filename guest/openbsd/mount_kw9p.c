/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina. */

/* Boot-time 9P2000.L mounts for OpenBSD. Each libfuse event loop owns
 * one connection, one export and one in-flight request. */
#include <sys/types.h>
#include <sys/param.h>
#include <sys/sysctl.h>
#include <sys/vsock.h>
#include <sys/wait.h>
#include <endian.h>
#include <err.h>
#include <errno.h>
#include <fuse/fuse.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

enum {
	Tstatfs = 8, Tlopen = 12, Tlcreate = 14, Tsymlink = 16, Treadlink = 22, Tgetattr = 24,
	Tsetattr = 26, Treaddir = 40, Tfsync = 50, Tlink = 70, Tmkdir = 72,
	Trenameat = 74, Tunlinkat = 76, Tversion = 100, Tattach = 104,
	Twalk = 110, Tread = 116, Twrite = 118, Tclunk = 120, Rlerror = 7,
	Root = 1, Msize = 32768, Qidsize = 13
};

static int sock = -1, export_index, ready_pipe = -1;
static uint32_t last_fid = Root;
static unsigned char msg[Msize];
static size_t pos, end;
static int wire_error;

static uint16_t
le16dec(const void *p)
{
	uint16_t v;
	memcpy(&v, p, sizeof(v));
	return letoh16(v);
}

static void
le16enc(void *p, uint16_t v)
{
	v = htole16(v);
	memcpy(p, &v, sizeof(v));
}

static uint32_t
le32dec(const void *p)
{
	uint32_t v;
	memcpy(&v, p, sizeof(v));
	return letoh32(v);
}

static void
le32enc(void *p, uint32_t v)
{
	v = htole32(v);
	memcpy(p, &v, sizeof(v));
}

static uint64_t
le64dec(const void *p)
{
	uint64_t v;
	memcpy(&v, p, sizeof(v));
	return letoh64(v);
}

static void
request(int type)
{
	pos = 7;
	end = sizeof(msg);
	wire_error = 0;
	msg[4] = type;
	le16enc(msg + 5, type == Tversion ? UINT16_MAX : 0);
}

static void
put(const void *data, size_t n)
{
	if (n > end - pos) {
		wire_error = -EMSGSIZE;
		return;
	}
	memcpy(msg + pos, data, n);
	pos += n;
}

static void put16(uint16_t v) { v = htole16(v); put(&v, sizeof(v)); }
static void put32(uint32_t v) { v = htole32(v); put(&v, sizeof(v)); }
static void put64(uint64_t v) { v = htole64(v); put(&v, sizeof(v)); }

static void
string(const char *s)
{
	size_t n = strlen(s);
	if (n > UINT16_MAX) {
		wire_error = -ENAMETOOLONG;
		return;
	}
	put16(n);
	put(s, n);
}

static int
transfer(void *data, size_t n, int writing)
{
	char *p = data;
	while (n) {
		ssize_t done = writing ? write(sock, p, n) : read(sock, p, n);
		if (done < 0 && errno == EINTR)
			continue;
		if (done <= 0)
			return -EIO;
		p += done;
		n -= done;
	}
	return 0;
}

/* The server returns Linux errnos on the .L wire. */
static int
remote_error(unsigned n)
{
	switch (n) {
	case 2: return -ENOENT;
	case 13: return -EACCES;
	case 17: return -EEXIST;
	case 18: return -EXDEV;
	case 20: return -ENOTDIR;
	case 21: return -EISDIR;
	case 22: return -EINVAL;
	case 30: return -EROFS;
	case 39: return -ENOTEMPTY;
	case 95: return -EOPNOTSUPP;
	case 116: return -ESTALE;
	default: return -EIO;
	}
}

static int
rpc(void)
{
	int reply = msg[4] + 1;
	uint16_t tag = le16dec(msg + 5);
	if (wire_error)
		return wire_error;
	le32enc(msg, pos);
	if (transfer(msg, pos, 1) || transfer(msg, 7, 0))
		goto broken;
	end = le32dec(msg);
	pos = 7;
	if (end < pos || end > sizeof(msg) || le16dec(msg + 5) != tag ||
	    transfer(msg + pos, end - pos, 0))
		goto broken;
	if (msg[4] == Rlerror && end == 11)
		return remote_error(le32dec(msg + 7));
	if (msg[4] == reply)
		return 0;
broken:
	if (sock >= 0)
		close(sock);
	sock = -1;
	return -EIO;
}

static int
clunk(uint32_t fid)
{
	request(Tclunk);
	put32(fid);
	return rpc();
}

/* Walk in protocol-sized batches, keeping root available for other requests. */
static int
walk(const char *path, uint32_t *fid)
{
	char copy[PATH_MAX], *rest = copy, *name;
	uint32_t from = Root;
	if (strlcpy(copy, path, sizeof(copy)) >= sizeof(copy))
		return -ENAMETOOLONG;
	if (last_fid >= UINT32_MAX - 1)
		return -EMFILE;
	*fid = ++last_fid;
	do {
		unsigned n = 0;
		request(Twalk);
		put32(from);
		put32(*fid);
		put16(0);
		while (n < 16 && (name = strsep(&rest, "/")) != NULL) {
			if (*name) {
				string(name);
				n++;
			}
		}
		le16enc(msg + 15, n);
		int e = rpc();
		if (!e && (end != 9 + n * Qidsize || le16dec(msg + 7) != n))
			e = -ENOENT;
		if (e) {
			if (from != Root)
				clunk(from);
			return e;
		}
		from = *fid;
	} while (rest);
	return 0;
}

static int
parent(const char *path, uint32_t *fid, const char **name)
{
	char dir[PATH_MAX];
	const char *slash = strrchr(path, '/');
	if (!slash || !slash[1] || (size_t)(slash - path) >= sizeof(dir))
		return -EINVAL;
	memcpy(dir, path, slash - path);
	dir[slash - path] = 0;
	*name = slash + 1;
	return walk(dir, fid);
}

static int
getattr9(const char *path, struct stat *st)
{
	uint32_t fid;
	int e = walk(path, &fid);
	if (e)
		return e;
	request(Tgetattr);
	put32(fid);
	put64(0x7ff);
	e = rpc();
	if (!e && end != 7 + 153)
		e = -EIO;
	if (!e) {
		const unsigned char *p = msg + 7 + 8;
		memset(st, 0, sizeof(*st));
		st->st_ino = le64dec(p + 5);
		p += Qidsize;
		st->st_mode = le32dec(p);
		st->st_uid = le32dec(p + 4);
		st->st_gid = le32dec(p + 8);
		p += 12;
		st->st_nlink = le64dec(p);
		st->st_rdev = le64dec(p + 8);
		st->st_size = le64dec(p + 16);
		st->st_blksize = le64dec(p + 24);
		st->st_blocks = le64dec(p + 32);
		st->st_atim = (struct timespec){le64dec(p + 40), le64dec(p + 48)};
		st->st_mtim = (struct timespec){le64dec(p + 56), le64dec(p + 64)};
		st->st_ctim = (struct timespec){le64dec(p + 72), le64dec(p + 80)};
	}
	clunk(fid);
	return e;
}

static int
open9(const char *path, struct fuse_file_info *fi)
{
	uint32_t fid;
	int e = walk(path, &fid);
	if (e)
		return e;
	request(Tlopen);
	put32(fid);
	put32((fi->flags & O_ACCMODE) | ((fi->flags & O_TRUNC) ? 512 : 0));
	e = rpc();
	if (e)
		clunk(fid);
	else
		fi->fh = fid;
	return e;
}

static int
release9(const char *path, struct fuse_file_info *fi)
{
	return clunk(fi->fh);
}

static int
io9(uint32_t fid, char *buf, size_t len, off_t off, int writing)
{
	size_t done = 0;
	while (done < len) {
		size_t n = MIN(len - done, Msize - 24);
		request(writing ? Twrite : Tread);
		put32(fid);
		put64(off + done);
		put32(n);
		if (writing)
			put(buf + done, n);
		int e = rpc();
		if (e)
			return done ? (int)done : e;
		if (end < 11)
			return -EIO;
		size_t got = le32dec(msg + 7);
		if (got > n || end != 11 + (writing ? 0 : got))
			return -EIO;
		if (!writing)
			memcpy(buf + done, msg + 11, got);
		done += got;
		if (got < n)
			break;
	}
	return done;
}

static int
read9(const char *path, char *buf, size_t n, off_t off, struct fuse_file_info *fi)
{
	return io9(fi->fh, buf, n, off, 0);
}

static int
write9(const char *path, const char *buf, size_t n, off_t off, struct fuse_file_info *fi)
{
	return io9(fi->fh, (char *)buf, n, off, 1);
}

static int
newnode(const char *path, mode_t mode, int dir)
{
	uint32_t fid;
	const char *name;
	int e = parent(path, &fid, &name);
	if (e)
		return e;
	request(dir ? Tmkdir : Tlcreate);
	put32(fid);
	string(name);
	if (!dir)
		put32(1);
	put32(mode & 0777);
	put32(getgid());
	e = rpc();
	clunk(fid);
	return e;
}

static int mkdir9(const char *path, mode_t mode) { return newnode(path, mode, 1); }
static int
mknod9(const char *path, mode_t mode, dev_t dev)
{
	return S_ISREG(mode) ? newnode(path, mode, 0) : -EOPNOTSUPP;
}

static int
unlinkat9(const char *path, int flags)
{
	uint32_t fid;
	const char *name;
	int e = parent(path, &fid, &name);
	if (e)
		return e;
	request(Tunlinkat);
	put32(fid);
	string(name);
	put32(flags);
	e = rpc();
	clunk(fid);
	return e;
}

static int unlink9(const char *path) { return unlinkat9(path, 0); }
static int rmdir9(const char *path) { return unlinkat9(path, 0x200); }

static int
rename9(const char *src, const char *dst)
{
	uint32_t from, to;
	const char *old, *new;
	int e = parent(src, &from, &old);
	if (e)
		return e;
	e = parent(dst, &to, &new);
	if (!e) {
		request(Trenameat);
		put32(from);
		string(old);
		put32(to);
		string(new);
		e = rpc();
		clunk(to);
	}
	clunk(from);
	return e;
}

static int
readdir9(const char *path, void *buf, fuse_fill_dir_t fill, off_t off,
    struct fuse_file_info *fi)
{
	if (off == 0 && fill(buf, ".", NULL, 1))
		return 0;
	if (off <= 1 && fill(buf, "..", NULL, 2))
		return 0;
	uint64_t cookie = off < 2 ? 0 : off - 2;
	for (;;) {
		request(Treaddir);
		put32(fi->fh);
		put64(cookie);
		put32(Msize - 11);
		int e = rpc();
		if (e)
			return e;
		if (end < 11 || le32dec(msg + 7) != end - 11)
			return -EIO;
		if (end == 11)
			return 0;
		for (pos = 11; pos < end;) {
			if (end - pos < 24)
				return -EIO;
			uint64_t next = le64dec(msg + pos + 13);
			size_t len = le16dec(msg + pos + 22);
			char name[NAME_MAX + 1];
			if (!len || len >= sizeof(name) || len > end - pos - 24 ||
			    next <= cookie || next > INT64_MAX - 2)
				return -EIO;
			struct stat st = { .st_ino = le64dec(msg + pos + 5),
			    .st_mode = msg[pos + 21] << 12 };
			memcpy(name, msg + pos + 24, len);
			name[len] = 0;
			if (fill(buf, name, &st, next + 2))
				return 0;
			cookie = next;
			pos += 24 + len;
		}
	}
}

static int
setattr9(const char *path, int mask, mode_t mode, off_t size, const struct timespec *ts)
{
	uint32_t fid;
	int e = walk(path, &fid);
	if (e)
		return e;
	if (ts) {
		for (int i = 0; i < 2; i++) {
			if (ts[i].tv_nsec != UTIME_OMIT) {
				mask |= 16 << i;
				if (ts[i].tv_nsec != UTIME_NOW)
					mask |= 128 << i;
			}
		}
	}
	request(Tsetattr);
	put32(fid);
	put32(mask);
	put32(mode);
	put32(0);
	put32(0);
	put64(size);
	for (int i = 0; i < 2; i++) {
		put64(ts ? ts[i].tv_sec : 0);
		put64(ts ? ts[i].tv_nsec : 0);
	}
	e = rpc();
	clunk(fid);
	return e;
}

static int chmod9(const char *p, mode_t m) { return setattr9(p, 1, m, 0, NULL); }
static int truncate9(const char *p, off_t n) { return setattr9(p, 8, 0, n, NULL); }

static int
utimens9(const char *path, const struct timespec ts[2])
{
	return setattr9(path, 0, 0, 0, ts);
}

static int
symlink9(const char *target, const char *path)
{
	uint32_t dir;
	const char *name;
	int e = parent(path, &dir, &name);
	if (e)
		return e;
	request(Tsymlink);
	put32(dir);
	string(name);
	string(target);
	put32(getgid());
	e = rpc();
	clunk(dir);
	return e;
}

static int
link9(const char *src, const char *dst)
{
	uint32_t file, dir;
	const char *name;
	int e = walk(src, &file);
	if (e)
		return e;
	e = parent(dst, &dir, &name);
	if (!e) {
		request(Tlink);
		put32(dir);
		put32(file);
		string(name);
		e = rpc();
		clunk(dir);
	}
	clunk(file);
	return e;
}

static int
statfs9(const char *path, struct statvfs *st)
{
	request(Tstatfs);
	put32(Root);
	int e = rpc();
	if (e)
		return e;
	if (end != 67)
		return -EIO;
	memset(st, 0, sizeof(*st));
	st->f_bsize = st->f_frsize = le32dec(msg + 11);
	st->f_blocks = le64dec(msg + 15);
	st->f_bfree = le64dec(msg + 23);
	st->f_bavail = le64dec(msg + 31);
	st->f_files = le64dec(msg + 39);
	st->f_favail = st->f_ffree = le64dec(msg + 47);
	st->f_fsid = le64dec(msg + 55);
	st->f_namemax = le32dec(msg + 63);
	return 0;
}

static int
readlink9(const char *path, char *out, size_t cap)
{
	uint32_t fid;
	int e = walk(path, &fid);
	if (e)
		return e;
	request(Treadlink);
	put32(fid);
	e = rpc();
	if (!e && (cap == 0 || end < 9 || le16dec(msg + 7) != end - 9))
		e = -EIO;
	if (!e) {
		size_t n = MIN(cap - 1, end - 9);
		memcpy(out, msg + 9, n);
		out[n] = 0;
	}
	clunk(fid);
	return e;
}

static int
fsync9(const char *path, int datasync, struct fuse_file_info *fi)
{
	request(Tfsync);
	put32(fi->fh);
	put32(datasync);
	return rpc();
}

static int
status(int result)
{
	int mib[] = { CTL_MACHDEP, KW9P_STATUS, export_index };
	return sysctl(mib, 3, NULL, NULL, &result, sizeof(result));
}

static void *
ready(struct fuse_conn_info *info)
{
	char ok = 1;
	if (write(ready_pipe, &ok, 1) != 1)
		err(1, "notify mount parent");
	close(ready_pipe);
	ready_pipe = -1;
	return NULL;
}

static const struct fuse_operations ops = {
	.init = ready, .getattr = getattr9, .open = open9, .release = release9,
	.read = read9, .write = write9, .fsync = fsync9,
	.opendir = open9, .readdir = readdir9, .releasedir = release9,
	.mkdir = mkdir9, .mknod = mknod9, .unlink = unlink9, .rmdir = rmdir9,
	.rename = rename9, .truncate = truncate9, .chmod = chmod9, .utimens = utimens9,
	.link = link9, .symlink = symlink9, .readlink = readlink9, .statfs = statfs9
};

static int
attach9(int index)
{
	struct sockaddr_vm a = { .svm_len = sizeof(a), .svm_family = AF_VSOCK,
	    .svm_cid = VMADDR_CID_HOST, .svm_port = 0x50000000U + index };
	sock = socket(AF_VSOCK, SOCK_STREAM, 0);
	if (sock == -1 || connect(sock, (struct sockaddr *)&a, sizeof(a)) == -1)
		return -errno;
	request(Tversion);
	put32(Msize);
	string("9P2000.L");
	int e = rpc();
	if (e)
		return e;
	if (end != 21 || le32dec(msg + 7) != Msize || le16dec(msg + 11) != 8 ||
	    memcmp(msg + 13, "9P2000.L", 8))
		return -EPROTO;
	request(Tattach);
	put32(Root);
	put32(UINT32_MAX);
	string("root");
	string("");
	put32(0);
	return rpc();
}

static int
mount_export(char *path, int ro)
{
	int e = attach9(export_index);
	if (e) {
		warnx("%s: 9P attach: %s", path, strerror(-e));
		return 1;
	}
	for (char *p = path + 1;; p++) {
		if (*p && *p != '/')
			continue;
		char c = *p;
		*p = 0;
		if (mkdir(path, 0755) == -1 && errno != EEXIST) {
			warn("%s", path);
			return 1;
		}
		*p = c;
		if (!c)
			break;
	}
	char *args[] = {"mount_kw9p", "-f", path, "-o", "ro", NULL};
	return fuse_main(ro ? 5 : 3, args, &ops, NULL);
}

int
main(void)
{
	signal(SIGPIPE, SIG_IGN);
	for (export_index = 0;; export_index++) {
		int mib[] = { CTL_MACHDEP, KW9P_EXPORT, export_index };
		char entry[PATH_MAX + 1];
		size_t n = sizeof(entry);
		if (sysctl(mib, 3, entry, &n, NULL, 0) == -1) {
			if (errno == ENOENT || errno == EOPNOTSUPP)
				return 0;
			err(1, "get export %d", export_index);
		}
		if (n < 3 || entry[1] != '/' || (entry[0] != 'r' && entry[0] != 'w'))
			errx(1, "invalid export %d", export_index);
		int fds[2];
		if (pipe(fds) == -1)
			err(1, "mount pipe");
		pid_t child = fork();
		if (child == 0) {
			close(fds[0]);
			ready_pipe = fds[1];
			if (setsid() == -1)
				err(1, "setsid");
			return mount_export(entry + 1, entry[0] == 'r') != 0;
		}
		close(fds[1]);
		char ok;
		ssize_t bytes;
		do {
			bytes = read(fds[0], &ok, 1);
		} while (bytes < 0 && errno == EINTR);
		close(fds[0]);
		if (child == -1 || bytes != 1) {
			warnx("failed to mount %s", entry + 1);
			status(-1);
			return 1;
		}
		if (status(1) == -1)
			err(1, "report mount");
	}
}

/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina */

/*
 * OpenBSD's makefs(8) on macOS (kernel/openbsd.sh tools): what its sources
 * expect of OpenBSD's headers and libc. Included first in every file.
 */
#include <sys/types.h>
#include <sys/stat.h>
#include <stddef.h>
#include <stdint.h>
#include <time.h>
#ifdef __linux__
#include <sys/sysmacros.h>	/* major(), minor(), makedev() */
#endif

/* OpenBSD's daddr_t is 64-bit (macOS's is 32). */
#define	daddr_t		int64_t

#ifdef __APPLE__
#define	st_atim		st_atimespec
#define	st_mtim		st_mtimespec
#define	st_ctim		st_ctimespec
#endif

#ifndef __APPLE__
/* glibc: OpenBSD's cdefs and param.h, and errc(3). */
#ifndef __dead
#define	__dead		__attribute__((__noreturn__))
#endif
#ifndef __unused
#define	__unused	__attribute__((__unused__))
#endif
#ifndef MAXBSIZE
#define	MAXBSIZE	(64 * 1024)
#endif
/*
 * No file flags or generation number in Linux's struct stat; makefs copies
 * both into the inodes. Read zeros from the padding the kernel clears.
 */
#define	st_flags	__glibc_reserved[0]
#define	st_gen		__glibc_reserved[1]
void	errc(int, int, const char *, ...);
struct disklabel *getdiskbyname(const char *);
#endif

void	*reallocarray(void *, size_t, size_t);
void	*recallocarray(void *, size_t, size_t, size_t);
int	pledge(const char *, const char *);
int	unveil(const char *, const char *);
void	srandom_deterministic(unsigned int);
int	scan_scaled(char *, long long *);
long long strtonum(const char *, long long, long long, const char **);

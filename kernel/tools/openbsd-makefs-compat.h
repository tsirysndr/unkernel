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

/* OpenBSD's daddr_t is 64-bit (macOS's is 32). */
#define	daddr_t		int64_t

#ifdef __APPLE__
#define	st_atim		st_atimespec
#define	st_mtim		st_mtimespec
#define	st_ctim		st_ctimespec
#endif

void	*reallocarray(void *, size_t, size_t);
void	*recallocarray(void *, size_t, size_t, size_t);
int	pledge(const char *, const char *);
long long strtonum(const char *, long long, long long, const char **);

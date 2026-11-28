/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina */

/*
 * OpenBSD's config(8) on another host (kernel/openbsd.sh tools): what
 * OpenBSD's libc has and the host's may not. Included in every file.
 */
#include <stddef.h>
#ifdef __linux__
#include <sys/sysmacros.h>	/* major(), minor(), makedev() */
#endif

void	*reallocarray(void *, size_t, size_t);
void	errc(int, int, const char *, ...);
int	pledge(const char *, const char *);
long long strtonum(const char *, long long, long long, const char **);

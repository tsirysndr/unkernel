/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina */

/*
 * FreeBSD's config(8) on macOS and Linux (kernel/freebsd.sh tools): what
 * its sources expect of FreeBSD's <sys/cdefs.h> and <sys/queue.h>.
 * Included first in every file.
 */
#include <sys/cdefs.h>
#include <sys/queue.h>
#include <stdint.h>

#ifndef __unused
#define	__unused	__attribute__((__unused__))
#endif
#ifndef __printflike
#define	__printflike(fmtarg, firstvararg) \
	__attribute__((__format__(__printf__, fmtarg, firstvararg)))
#endif
#ifndef __DECONST
#define	__DECONST(type, var)	((type)(uintptr_t)(const void *)(var))
#endif
#ifndef SLIST_FOREACH_SAFE
#define	SLIST_FOREACH_SAFE(var, head, field, tvar)			\
	for ((var) = SLIST_FIRST((head));				\
	    (var) && ((tvar) = SLIST_NEXT((var), field), 1);		\
	    (var) = (tvar))
#endif

/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina */

/*
 * OpenBSD's makefs(8) on macOS (kernel/openbsd.sh tools): OpenBSD's libc
 * functions it calls, and stubs for the file systems left out (only FFS
 * is built).
 */

#include <ctype.h>
#include <err.h>
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>

#ifndef __APPLE__
/* errc(3): err(3) with the error code given. */
void
errc(int eval, int code, const char *fmt, ...)
{
	va_list ap;

	va_start(ap, fmt);
	errno = code;
	verr(eval, fmt, ap);
	va_end(ap);
}

/* getdiskbyname(3): no disktab(5) here; only the disklabel= option asks. */
struct disklabel *
getdiskbyname(const char *name)
{
	return NULL;
}
#endif

int
pledge(const char *promises, const char *execpromises)
{
	return 0;
}

int
unveil(const char *path, const char *permissions)
{
	return 0;
}

void
srandom_deterministic(unsigned int seed)
{
	srandom(seed);
}

/* scan_scaled(3): "512", "64k", "2g", "1.5M" in bytes. */
int
scan_scaled(char *s, long long *result)
{
	long double v;
	char *end;

	errno = 0;
	v = strtold(s, &end);
	if (end == s || v < 0) {
		errno = EINVAL;
		return -1;
	}
	switch (toupper((unsigned char)*end)) {
	case 'E': v *= 1024;	/* FALLTHROUGH */
	case 'P': v *= 1024;	/* FALLTHROUGH */
	case 'T': v *= 1024;	/* FALLTHROUGH */
	case 'G': v *= 1024;	/* FALLTHROUGH */
	case 'M': v *= 1024;	/* FALLTHROUGH */
	case 'K': v *= 1024;	/* FALLTHROUGH */
	case 'B': end++;	/* FALLTHROUGH */
	case '\0': break;
	default:
		errno = EINVAL;
		return -1;
	}
	if (*end != '\0' || v > (long double)INT64_MAX) {
		errno = *end != '\0' ? EINVAL : ERANGE;
		return -1;
	}
	*result = (long long)v;
	return 0;
}

#define	NOT_BUILT(fs) \
	void fs##_prep_opts(void *o) {} \
	void fs##_cleanup_opts(void *o) {} \
	int fs##_parse_opts(const char *opt, void *o) { return 0; } \
	void fs##_makefs(const char *i, const char *d, void *r, void *o) \
	{ errx(1, #fs ": not built (kernel/openbsd.sh builds only ffs)"); }

NOT_BUILT(cd9660)
NOT_BUILT(msdos)

#if !defined(__OpenBSD__) && !defined(__APPLE__)
/* strtonum(3), which glibc lacks. */
#include <limits.h>
long long
strtonum(const char *s, long long minval, long long maxval, const char **errstr)
{
	long long v;
	char *end;

	if (minval > maxval) {
		if (errstr) *errstr = "invalid";
		errno = EINVAL;
		return 0;
	}
	errno = 0;
	v = strtoll(s, &end, 10);
	if (end == s || *end != '\0') {
		if (errstr) *errstr = "invalid";
		errno = EINVAL;
		return 0;
	}
	if ((v == LLONG_MIN && errno == ERANGE) || v < minval) {
		if (errstr) *errstr = "too small";
		errno = ERANGE;
		return 0;
	}
	if ((v == LLONG_MAX && errno == ERANGE) || v > maxval) {
		if (errstr) *errstr = "too large";
		errno = ERANGE;
		return 0;
	}
	if (errstr) *errstr = NULL;
	return v;
}
#endif

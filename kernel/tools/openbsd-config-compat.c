/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (c) 2026 Tsiry Sandratraina */

/* OpenBSD's config(8) on another host: see openbsd-config-compat.h. */

#include <errno.h>
#include <stdint.h>
#include <stdlib.h>

int
pledge(const char *promises, const char *execpromises)
{
	return 0;
}

void *
reallocarray(void *p, size_t n, size_t size)
{
	if (size != 0 && n > SIZE_MAX / size) {
		errno = ENOMEM;
		return NULL;
	}
	return realloc(p, n * size);
}

/* -e (editing a kernel binary's configuration) is not built. */
int
ukc(char *file, char *outfile, int uflag, int force)
{
	return 1;
}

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

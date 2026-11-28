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

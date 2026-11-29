/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (C) 2026 Tsiry Sandratraina */

/*
 * The types of AppleKeyStore's file system key services (a closed kext) as
 * the HFS kext uses them, for the XNU kernel it is built into: there is no
 * key store, the platform function that would hand the services out is
 * not there, and content protection is off on macOS.
 */

#ifndef _KW_APPLEKEYSTOREFSSERVICES_H_
#define _KW_APPLEKEYSTOREFSSERVICES_H_

#include <stdint.h>

#define kAKSFileSystemKeyServices "aks-fs-key-services"

typedef struct aks_cred *aks_cred_t;
typedef struct aks_wrapped_key *aks_wrapped_key_t;
typedef struct aks_raw_key *aks_raw_key_t;
typedef int cp_key_class_t;

typedef struct {
	int (*unwrap_key)(aks_cred_t, const aks_wrapped_key_t, aks_raw_key_t);
	int (*rewrap_key)(aks_cred_t, cp_key_class_t, const aks_wrapped_key_t, aks_wrapped_key_t);
	int (*new_key)(aks_cred_t, cp_key_class_t, aks_raw_key_t, aks_wrapped_key_t);
	int (*backup_key)(aks_cred_t, const aks_wrapped_key_t, aks_wrapped_key_t);
} aks_file_system_key_services_t;

#endif /* _KW_APPLEKEYSTOREFSSERVICES_H_ */

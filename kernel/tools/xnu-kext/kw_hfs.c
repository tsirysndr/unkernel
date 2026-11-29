/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (C) 2026 Tsiry Sandratraina */

/*
 * The HFS kexts' start (HFSEncodings and HFS) for the XNU kernel it is built into (kernel/xnu.sh):
 * what com_apple_filesystems_hfs::start() (core/hfs_iokit.cpp) does when
 * IOKit matches it, run from bsd_init() instead (bsd/dev/wasm/kw_kexts.c).
 */

#include <sys/mount.h>
#include <sys/vnode.h>
#include <sys/sysctl.h>
#include <libkern/libkern.h>

extern struct vnodeopv_desc hfs_vnodeop_opv_desc;
extern struct vnodeopv_desc hfs_specop_opv_desc;
extern struct vnodeopv_desc hfs_fifoop_opv_desc;
extern struct vfsops hfs_vfsops;
extern void hfs_init_zones(void);
extern void hfs_sysctl_register(void);
extern void hfs_converterinit(void);

#ifndef VFS_TBLVNOP_SECLUDE_RENAME
#define VFS_TBLVNOP_SECLUDE_RENAME 0
#endif

int kw_hfs_start(void);
uint32_t OSKextGetCurrentLoadTag(void);

/* libkmod's, from the kext's kmod_info: it is the kernel's (tag 0). */
uint32_t
OSKextGetCurrentLoadTag(void)
{
	return 0;
}

static vfstable_t kw_hfs_vfs;

int
kw_hfs_start(void)
{
	struct vnodeopv_desc *op_descs[] = {
		&hfs_vnodeop_opv_desc,
		&hfs_specop_opv_desc,
		&hfs_fifoop_opv_desc,
	};
	struct vfs_fsentry vfe = {
		.vfe_vfsops = &hfs_vfsops,
		.vfe_vopcnt = sizeof(op_descs) / sizeof(op_descs[0]),
		.vfe_opvdescs = op_descs,
		.vfe_fsname = "hfs",
		.vfe_flags = (VFS_TBLNOTYPENUM | VFS_TBLLOCALVOL | VFS_TBLREADDIR_EXTENDED
	    | VFS_TBL64BITREADY | VFS_TBLVNOP_PAGEOUTV2 | VFS_TBLVNOP_PAGEINV2
	    | VFS_TBLTHREADSAFE | VFS_TBLCANMOUNTROOT | VFS_TBLVNOP_SECLUDE_RENAME
	    | VFS_TBLNATIVEXATTR),
	};
	int ret;

	/* HFSEncodings.kext's start (hfs_encodings/hfs_encodings_kext.cpp). */
	hfs_converterinit();
	ret = vfs_fsadd(&vfe, &kw_hfs_vfs);

	if (ret != 0) {
		printf("hfs: vfs_fsadd failed: %d\n", ret);
		return ret;
	}
	hfs_init_zones();
	hfs_sysctl_register();
	return 0;
}

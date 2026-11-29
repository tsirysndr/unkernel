/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (C) 2026 Tsiry Sandratraina */

/*
 * The SDK's TargetConditionals.h, for the kexts built into the XNU kernel
 * (kernel/xnu.sh): macOS on arm64.
 */

#ifndef _KW_TARGETCONDITIONALS_H_
#define _KW_TARGETCONDITIONALS_H_

#define TARGET_OS_MAC                   1
#define TARGET_OS_OSX                   1
#define TARGET_OS_IPHONE                0
#define TARGET_OS_IOS                   0
#define TARGET_OS_IOS_ONLY              0
#define TARGET_OS_WATCH                 0
#define TARGET_OS_TV                    0
#define TARGET_OS_VISION                0
#define TARGET_OS_BRIDGE                0
#define TARGET_OS_DRIVERKIT             0
#define TARGET_OS_MACCATALYST           0
#define TARGET_OS_SIMULATOR             0
#define TARGET_OS_EMBEDDED              0
#define TARGET_CPU_ARM64                1
#define TARGET_CPU_X86_64               0
#define TARGET_RT_64_BIT                1
#define TARGET_RT_LITTLE_ENDIAN         1

#endif /* _KW_TARGETCONDITIONALS_H_ */

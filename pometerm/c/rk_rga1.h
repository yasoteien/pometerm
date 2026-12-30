/* SPDX-License-Identifier: GPL-2.0 WITH Linux-syscall-note */
/* /dev/rga1: the 2D copier (RGA1) of the RK3128. Only what is used here. */
#ifndef _UAPI_RK_RGA1_H
#define _UAPI_RK_RGA1_H
#include <linux/ioctl.h>
#include <linux/types.h>

/* Gives a dmabuf a number; EINVAL when its memory is not contiguous. */
struct rga1_import {
	__s32 fd;
	__u32 handle;		/* out */
	__u64 size;		/* out */
};

/* A picture; the format is one of drm_fourcc.h. */
struct rga1_surf {
	__u32 handle;
	__u32 format;
	__u32 stride;		/* bytes */
	__u32 offset;
	__u32 offset_uv;
	__u32 pad;
};

#define RGA1_COPY 0

struct rga1_op {
	__u32 type, flags;
	struct rga1_surf src, dst;
	__u16 sx, sy, sw, sh;	/* from, in pixels */
	__u16 dx, dy, dw, dh;	/* to */
	__u32 color, color2;
	__u32 alpha;
	__u32 pad;		/* 0 */
};

#define RGA1_MAX_OPS 256
struct rga1_run {
	__u64 ops;		/* struct rga1_op, done from the first on */
	__u32 count;
	__u32 flags;		/* 0 */
	__u64 hw_ns;		/* out: how long it worked */
};

#define RGA1_IOC_IMPORT		_IOWR('G', 0x40, struct rga1_import)
#define RGA1_IOC_RELEASE	_IOW('G', 0x41, __u32)
#define RGA1_IOC_RUN		_IOWR('G', 0x42, struct rga1_run)	/* waits until it is done */
#endif

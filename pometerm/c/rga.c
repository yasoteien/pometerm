/* SPDX-License-Identifier: GPL-2.0-or-later
 * Copyright (C) 2026 yasoteien
 *
 * Copies rows between buffers of the display with the 2D copier of the chip:
 * it is as fast as the processor, which can do something else meanwhile. */
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>
#include "rk_rga1.h"
#include "vop.h"

/* A descriptor, or -errno: this kernel or chip has none. */
int pm_rga_open(void)
{
	int fd = open("/dev/rga1", O_RDWR | O_CLOEXEC);

	return fd < 0 ? -errno : fd;
}

/* The number of a buffer (1 and up), or -errno. */
int pm_rga_import(int rga, struct vop *v, const struct vop_buf *b)
{
	struct rga1_import a = { .fd = vop_buf_export(v, b) };
	int r;

	if (a.fd < 0) return a.fd;
	r = ioctl(rga, RGA1_IOC_IMPORT, &a) ? -errno : (int)a.handle;
	close(a.fd);
	return r;
}

struct pm_rows { int32_t from, to, count; };

/* Copies whole rows of one buffer into another. */
int pm_rga_rows(int rga, int from, int to, const struct vop_buf *b, const struct pm_rows *rows, int n)
{
	struct rga1_op ops[64];
	struct rga1_run run = { .ops = (uintptr_t)ops, .count = (__u32)n };
	int r;

	if (n > 64) return -E2BIG;
	memset(ops, 0, sizeof ops);
	for (int i = 0; i < n; i++) {
		struct rga1_op *o = &ops[i];

		o->type = RGA1_COPY;
		o->src = (struct rga1_surf){ .handle = (__u32)from, .format = b->fourcc, .stride = b->pitch[0] };
		o->dst = o->src;
		o->dst.handle = (__u32)to;
		o->sy = (__u16)rows[i].from;
		o->dy = (__u16)rows[i].to;
		o->sw = o->dw = (__u16)b->w;
		o->sh = o->dh = (__u16)rows[i].count;
		o->alpha = 255;
	}
	do r = ioctl(rga, RGA1_IOC_RUN, &run) ? -errno : 0; while (r == -EINTR);
	return r;
}

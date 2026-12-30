/* SPDX-License-Identifier: MIT
 * Puts pictures straight on the planes of the Rockchip VOP (RK3128) through
 * atomic KMS: no GPU, no X, only libdrm.
 * Plane 0: RGB565, XRGB8888, NV12 and so on, scaled by the VOP. No alpha.
 * Plane 1: above plane 0; RGB only, not scaled. ARGB8888 has alpha per pixel.
 *          The colours are NOT multiplied by alpha: the VOP does that.
 * All calls return 0 or more, or -errno. One vop belongs to one thread.
 */
#ifndef POMERA_VOP_H
#define POMERA_VOP_H
#include <stdint.h>
#include <drm_fourcc.h>
#include <xf86drmMode.h>
#ifdef __cplusplus
extern "C" {
#endif

struct vop;

struct vop_buf {
	uint32_t fb, handle, fourcc;
	int w, h;
	uint32_t pitch[2], offset[2];	/* [1]: the chroma of NV12 */
	uint64_t size;
	uint8_t *map;			/* only from vop_buf_new; not cached: fast to write, slow to read */
	int owned;			/* used inside */
};

/* fd = -1: opens the device itself; else uses this one and does not close it.
 * Remembers the picture shown now; vop_close brings it back. */
int vop_open(struct vop **out, int fd);
void vop_close(struct vop *v);		/* waits, then the old picture and mode; v may be NULL */

int vop_restore(struct vop *v);		/* the old picture and mode; before vop_buf_free the screen never goes black */
/* For virtual terminals. suspend: the old picture, and gives the screen away.
 * resume: takes it back (both planes must be set again before the commit). */
int vop_suspend(struct vop *v);
int vop_resume(struct vop *v);

int vop_fd(const struct vop *v);	/* for poll; at POLLIN call vop_dispatch */
int vop_width(const struct vop *v);
int vop_height(const struct vop *v);
double vop_hz(const struct vop *v);	/* worked out from the mode, such as 59.993 */

/* Another refresh rate with the same pixel clock, from the next commit on
 * (which waits until it is done). 0: the old one. */
int vop_set_hz(struct vop *v, double hz);

int vop_buf_new(struct vop *v, int w, int h, uint32_t fourcc, struct vop_buf *b);	/* contiguous memory */
/* A dmabuf as a picture; -EINVAL when it is not contiguous. The caller closes dfd. */
int vop_buf_import(struct vop *v, int dfd, int w, int h, uint32_t fourcc,
		   const uint32_t pitch[2], const uint32_t offset[2], struct vop_buf *b);
/* A GEM handle of the same fd; it is not closed. */
int vop_buf_wrap(struct vop *v, uint32_t handle, int w, int h, uint32_t fourcc,
		 const uint32_t pitch[2], const uint32_t offset[2], struct vop_buf *b);
int vop_buf_export(struct vop *v, const struct vop_buf *b);	/* a dmabuf descriptor */
void vop_buf_free(struct vop *v, struct vop_buf *b);
/* 1: shown, on its way, or next. Do not write to it until this is 0. */
int vop_buf_busy(const struct vop *v, const struct vop_buf *b);

/* memset with pauses: a long fill at full speed keeps the VOP from reading
 * its lines, and the picture jumps for a moment. */
void vop_fill(void *dst, int byte, uint64_t size);

struct vop_rect { int x, y, w, h; };
/* What the next commit shows; NULL: all of it. A plane that is not set stays. */
int vop_plane(struct vop *v, int plane, const struct vop_buf *b, const struct vop_rect *src, const struct vop_rect *dst);
int vop_plane_off(struct vop *v, int plane);
int vop_yuv(struct vop *v, int bt709, int full);	/* -ENOTSUP when the kernel has no choice */
int vop_alpha(struct vop *v, int premul);		/* 0 (default): colours not multiplied by alpha */

/* Shows everything that was set, at one vsync, without waiting. -EBUSY while
 * the last one is on its way. After an error the screen is as before. */
int vop_commit(struct vop *v);
int vop_pending(const struct vop *v);
int vop_dispatch(struct vop *v);	/* takes the news of finished flips, without waiting */
int vop_wait(struct vop *v, int timeout_ms);
/* Number and time (CLOCK_MONOTONIC, us) of the vsync of the last flip. */
void vop_last_flip(const struct vop *v, uint32_t *seq, int64_t *us);

struct vop_rect vop_fit(const struct vop *v, int sw, int sh);	/* centred, as large as it goes */

#ifdef __cplusplus
}
#endif
#endif

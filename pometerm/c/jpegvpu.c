/* SPDX-License-Identifier: GPL-2.0-or-later
 * Copyright (C) 2026 yasoteien
 *
 * One JPEG through the decoder of the VPU (hantro, V4L2 memory to memory),
 * into contiguous memory that the display can show as it is. */
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
#include <linux/videodev2.h>

#define FILE_SIDE V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE
#define PICTURE_SIDE V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE

struct pm_frame {
	int32_t dmabuf;
	int32_t width, height;	/* what is to be seen */
	int32_t lines;		/* of the light, before the colours begin */
	uint32_t pitch, fourcc;
};

static int xioctl(int fd, unsigned long number, void *arg)
{
	int r;

	do r = ioctl(fd, number, arg); while (r < 0 && errno == EINTR);
	return r < 0 ? -errno : 0;
}

/* Size and sampling of a baseline JPEG with three components. */
static int read_header(const uint8_t *p, size_t n, unsigned *w, unsigned *h, unsigned *sampling)
{
	size_t i = 2;

	if (n < 4 || p[0] != 0xff || p[1] != 0xd8) return -1;
	while (i + 4 <= n) {
		unsigned marker = p[i + 1], size = (unsigned)p[i + 2] << 8 | p[i + 3];

		if (p[i] != 0xff) return -1;
		if (marker == 0xff) { i++; continue; }
		if (marker == 0xc0 || marker == 0xc1) {
			if (size < 17 || i + 2 + size > n || p[i + 4] != 8 || p[i + 9] != 3) return -1;
			if (p[i + 14] != 0x11 || p[i + 17] != 0x11) return -1;
			*h = (unsigned)p[i + 5] << 8 | p[i + 6];
			*w = (unsigned)p[i + 7] << 8 | p[i + 8];
			*sampling = p[i + 11];
			return 0;
		}
		if (marker == 0xda || marker == 0xc2 || size < 2) return -1;
		i += 2 + size;
	}
	return -1;
}

/* The device that takes JPEG; its number is not always the same. */
static int open_decoder(void)
{
	for (int i = 0; i < 16; i++) {
		char name[32];
		int fd;

		snprintf(name, sizeof name, "/dev/video%d", i);
		if ((fd = open(name, O_RDWR | O_NONBLOCK | O_CLOEXEC)) < 0) continue;
		for (unsigned k = 0; k < 32; k++) {
			struct v4l2_fmtdesc d = { .index = k, .type = FILE_SIDE };
			if (xioctl(fd, VIDIOC_ENUM_FMT, &d)) break;
			if (d.pixelformat == V4L2_PIX_FMT_JPEG) return fd;
		}
		close(fd);
	}
	return -ENODEV;
}

static int queue(int fd, unsigned type, size_t used)
{
	struct v4l2_plane pl = { .bytesused = (uint32_t)used };
	struct v4l2_buffer b = { .type = type, .memory = V4L2_MEMORY_MMAP, .length = 1, .field = V4L2_FIELD_NONE, .m.planes = &pl };

	return xioctl(fd, VIDIOC_QBUF, &b);
}

static int dequeue(int fd, unsigned type)
{
	struct v4l2_plane pl = { 0 };
	struct v4l2_buffer b = { .type = type, .memory = V4L2_MEMORY_MMAP, .length = 1, .m.planes = &pl };
	int r;

	while ((r = xioctl(fd, VIDIOC_DQBUF, &b)) == -EAGAIN) {
		struct pollfd p = { .fd = fd, .events = type == FILE_SIDE ? POLLOUT : POLLIN };
		if (poll(&p, 1, 3000) == 0) return -ETIMEDOUT;	/* the driver gives up after 2 s */
	}
	return r ? r : b.flags & V4L2_BUF_FLAG_ERROR ? -EIO : 0;
}

/* 0, or -errno: this one is for libjpeg. The caller closes out->dmabuf; the
 * decoder is free again when this returns. most: bytes for the picture. */
int pm_vpu_jpeg(const uint8_t *data, size_t size, size_t most, struct pm_frame *out)
{
	struct v4l2_format file = { .type = FILE_SIDE }, pic = { .type = PICTURE_SIDE };
	struct v4l2_requestbuffers rb = { .count = 1, .memory = V4L2_MEMORY_MMAP };
	struct v4l2_exportbuffer ex = { .type = PICTURE_SIDE, .flags = O_CLOEXEC | O_RDWR, .fd = -1 };
	struct v4l2_plane pl = { 0 };
	struct v4l2_buffer b = { .type = FILE_SIDE, .memory = V4L2_MEMORY_MMAP, .length = 1, .m.planes = &pl };
	unsigned w, h, sampling, types[2] = { FILE_SIDE, PICTURE_SIDE };
	void *map;
	int fd, r;

	if (read_header(data, size, &w, &h, &sampling) || (sampling != 0x22 && sampling != 0x21)) return -EINVAL;
	if (w < 48 || h < 48 || w > 8176 || h > 8176 || (uint64_t)w * h * 2 > most) return -EINVAL;
	if ((fd = open_decoder()) < 0) return fd;

	file.fmt.pix_mp.width = pic.fmt.pix_mp.width = w;
	file.fmt.pix_mp.height = pic.fmt.pix_mp.height = h;
	file.fmt.pix_mp.num_planes = pic.fmt.pix_mp.num_planes = 1;
	file.fmt.pix_mp.pixelformat = V4L2_PIX_FMT_JPEG;
	file.fmt.pix_mp.plane_fmt[0].sizeimage = (uint32_t)size;
	out->fourcc = pic.fmt.pix_mp.pixelformat = sampling == 0x22 ? V4L2_PIX_FMT_NV12 : V4L2_PIX_FMT_NV16;
	if ((r = xioctl(fd, VIDIOC_S_FMT, &file)) || (r = xioctl(fd, VIDIOC_S_FMT, &pic))) goto end;
	r = -EINVAL;
	if (file.fmt.pix_mp.pixelformat != V4L2_PIX_FMT_JPEG || pic.fmt.pix_mp.pixelformat != out->fourcc ||
	    pic.fmt.pix_mp.width < w || pic.fmt.pix_mp.height < h) goto end;

	rb.type = FILE_SIDE;
	if ((r = xioctl(fd, VIDIOC_REQBUFS, &rb)) || (r = xioctl(fd, VIDIOC_QUERYBUF, &b))) goto end;
	rb.type = PICTURE_SIDE;
	if ((r = xioctl(fd, VIDIOC_REQBUFS, &rb)) || (r = xioctl(fd, VIDIOC_EXPBUF, &ex))) goto end;
	r = -ENOSPC;
	if (pl.length < size) goto end;
	map = mmap(NULL, pl.length, PROT_READ | PROT_WRITE, MAP_SHARED, fd, pl.m.mem_offset);
	if (map == MAP_FAILED) { r = -errno; goto end; }
	memcpy(map, data, size);
	munmap(map, pl.length);
	if ((r = xioctl(fd, VIDIOC_STREAMON, &types[0])) || (r = xioctl(fd, VIDIOC_STREAMON, &types[1])) ||
	    (r = queue(fd, PICTURE_SIDE, 0)) || (r = queue(fd, FILE_SIDE, size)) || (r = dequeue(fd, PICTURE_SIDE))) goto end;
	out->dmabuf = ex.fd;
	out->width = (int32_t)w;
	out->height = (int32_t)h;
	out->pitch = pic.fmt.pix_mp.plane_fmt[0].bytesperline;
	out->lines = (int32_t)pic.fmt.pix_mp.height;
end:
	if (r && ex.fd >= 0) close(ex.fd);
	close(fd);	/* also ends the streams and gives its other memory back */
	return r;
}

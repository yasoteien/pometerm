/* SPDX-License-Identifier: GPL-2.0-or-later
 * Copyright (C) 2026 yasoteien
 *
 * JPEG and PNG, row by row, through libjpeg and libpng. Both report errors
 * with longjmp, which must not go through Rust. */
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <jpeglib.h>
#include <jerror.h>
#include <png.h>

struct pm_image {
	jmp_buf back;
	char text[200];
	size_t most;		/* bytes that it may take in memory at once */
	int width, height, channels;
	/* JPEG */
	int is_jpeg, cut, adobe;
	struct jpeg_decompress_struct j;
	struct jpeg_error_mgr je;
	/* PNG */
	png_structp p;
	png_infop pi;
	const uint8_t *data;
	size_t left;
	uint8_t *line, *all;	/* one row; or all of them */
	int y;
};

static void jpeg_fatal(j_common_ptr c)
{
	struct pm_image *m = c->client_data;

	c->err->format_message(c, m->text);
	longjmp(m->back, 1);
}

/* Warnings: only the one for a file that is cut short matters. */
static void jpeg_message(j_common_ptr c, int level)
{
	struct pm_image *m = c->client_data;

	if (level < 0 && c->err->msg_code == JWRN_JPEG_EOF) m->cut = 1;
}

static void png_fatal(png_structp p, png_const_charp text)
{
	struct pm_image *m = png_get_error_ptr(p);

	snprintf(m->text, sizeof m->text, "%s", text);
	longjmp(m->back, 1);
}

static void png_note(png_structp p, png_const_charp text) { (void)p; (void)text; }

static void png_read(png_structp p, png_bytep to, size_t n)
{
	struct pm_image *m = png_get_io_ptr(p);

	if (n > m->left) png_error(p, "Premature end of PNG file");
	memcpy(to, m->data, n);
	m->data += n;
	m->left -= n;
}

static void open_jpeg(struct pm_image *m, const uint8_t *data, size_t size, int w, int h)
{
	m->is_jpeg = 1;
	m->j.err = jpeg_std_error(&m->je);
	m->je.error_exit = jpeg_fatal;
	m->je.emit_message = jpeg_message;
	m->j.client_data = m;
	jpeg_create_decompress(&m->j);
	m->j.client_data = m;	/* it was cleared */
	jpeg_mem_src(&m->j, data, size);
	jpeg_read_header(&m->j, TRUE);
	if (jpeg_has_multiple_scans(&m->j)) {	/* needs all of it at once */
		uint64_t need = 0;
		for (int i = 0; i < m->j.num_components; i++)
			need += (uint64_t)m->j.comp_info[i].width_in_blocks * m->j.comp_info[i].height_in_blocks * sizeof(JBLOCK);
		if (need > m->most) {
			snprintf(m->text, sizeof m->text, "%ux%u, progressive: too large", m->j.image_width, m->j.image_height);
			longjmp(m->back, 1);
		}
	}
	/* The decoder can make it 1/2, 1/4 or 1/8 as large at no cost. */
	m->j.scale_num = 1;
	for (m->j.scale_denom = 8; m->j.scale_denom > 1; m->j.scale_denom /= 2)
		if (m->j.image_width / m->j.scale_denom >= (unsigned)w && m->j.image_height / m->j.scale_denom >= (unsigned)h) break;
	m->j.out_color_space = JCS_RGB;
	if (m->j.jpeg_color_space == JCS_CMYK || m->j.jpeg_color_space == JCS_YCCK) m->j.out_color_space = JCS_CMYK;
	m->adobe = m->j.saw_Adobe_marker;
	jpeg_start_decompress(&m->j);
	m->width = (int)m->j.output_width;
	m->height = (int)m->j.output_height;
	m->channels = m->j.output_components;
	m->line = malloc((size_t)m->width * (size_t)m->channels);
}

static void open_png(struct pm_image *m, const uint8_t *data, size_t size)
{
	png_uint_32 w, h;
	int depth, type, interlace;
	size_t row;

	m->p = png_create_read_struct(PNG_LIBPNG_VER_STRING, m, png_fatal, png_note);
	if (m->p) m->pi = png_create_info_struct(m->p);
	if (!m->pi) longjmp(m->back, 1);
	m->data = data;
	m->left = size;
	png_set_read_fn(m->p, m, png_read);
	png_set_user_limits(m->p, 32768, 32768);
	png_read_info(m->p, m->pi);
	png_get_IHDR(m->p, m->pi, &w, &h, &depth, &type, &interlace, NULL, NULL);
	png_set_expand(m->p);
	png_set_strip_16(m->p);
	png_set_gray_to_rgb(m->p);
	png_set_interlace_handling(m->p);
	png_read_update_info(m->p, m->pi);
	row = png_get_rowbytes(m->p, m->pi);
	m->width = (int)w;
	m->height = (int)h;
	m->channels = png_get_channels(m->p, m->pi);
	if (interlace == PNG_INTERLACE_NONE) {
		m->line = malloc(row);
		return;
	}
	if ((uint64_t)row * h > m->most) png_error(m->p, "too large");
	m->all = malloc(row * h);
	if (!m->all) png_error(m->p, "out of memory");
	for (int pass = 0; pass < 7; pass++)
		for (png_uint_32 y = 0; y < h; y++) png_read_row(m->p, m->all + y * row, NULL);
}

/* w and h: a JPEG larger than this may come out smaller, but not below it.
 * most: bytes for the few kinds of files that have to be in memory whole.
 * data stays in use. When m->text is not empty, it did not work. */
struct pm_image *pm_image_open(const uint8_t *data, size_t size, int w, int h, size_t most)
{
	struct pm_image *m = calloc(1, sizeof *m);

	if (!m) return m;
	m->most = most;
	if (setjmp(m->back)) return m;
	if (size >= 8 && !png_sig_cmp(data, 0, 8)) open_png(m, data, size);
	else open_jpeg(m, data, size, w, h);
	if (!m->line && !m->all) snprintf(m->text, sizeof m->text, "out of memory");
	return m;
}

const char *pm_image_error(const struct pm_image *m) { return m->text; }
int pm_image_width(const struct pm_image *m) { return m->width; }
int pm_image_height(const struct pm_image *m) { return m->height; }

static int next_line(struct pm_image *m)
{
	if (*m->text || m->y >= m->height || setjmp(m->back)) return -1;
	if (m->is_jpeg) jpeg_read_scanlines(&m->j, &m->line, 1);
	else if (!m->all) png_read_row(m->p, m->line, NULL);
	if (m->cut) snprintf(m->text, sizeof m->text, "Premature end of JPEG file");
	return m->cut ? -1 : 0;
}

/* The next row as red, green and blue, over black. Not 0: it did not work. */
int pm_image_row(struct pm_image *m, uint8_t *to)
{
	const uint8_t *s;

	if (next_line(m)) return -1;
	s = m->all ? m->all + (size_t)m->y * (size_t)m->width * (size_t)m->channels : m->line;
	m->y++;
	if (m->channels == 3) {
		memcpy(to, s, (size_t)m->width * 3);
		return 0;
	}
	for (int x = 0; x < m->width; x++, s += 4, to += 3) {
		if (!m->is_jpeg) {
			for (int i = 0; i < 3; i++) to[i] = (uint8_t)(s[i] * s[3] / 255);
		} else if (m->adobe) {	/* written upside down */
			for (int i = 0; i < 3; i++) to[i] = (uint8_t)(s[i] * s[3] / 255);
		} else {
			for (int i = 0; i < 3; i++) to[i] = (uint8_t)((255 - s[i]) * (255 - s[3]) / 255);
		}
	}
	return 0;
}

void pm_image_close(struct pm_image *m)
{
	if (!m) return;
	if (!setjmp(m->back)) {
		if (m->is_jpeg) jpeg_destroy_decompress(&m->j);
		if (m->p) png_destroy_read_struct(&m->p, &m->pi, NULL);
	}
	free(m->line);
	free(m->all);
	free(m);
}

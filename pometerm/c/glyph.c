/* SPDX-License-Identifier: GPL-2.0-or-later
 * Copyright (C) 2026 yasoteien
 *
 * The little of FreeType that is needed, so that none of its structs has to
 * be written down again in Rust (their sizes differ between 32 and 64 bits). */
#include <stdint.h>
#include <stdlib.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_OUTLINE_H

struct pm_glyph {
	const uint8_t *map;	/* one byte per pixel, valid until the next call */
	int32_t width, rows, pitch, left, top, advance;
};
struct pm_font { FT_Library lib; FT_Face face; };

struct pm_font *pm_font_open(const char *path, int index)
{
	struct pm_font *f = calloc(1, sizeof *f);

	if (!f) return NULL;
	if (FT_Init_FreeType(&f->lib)) { free(f); return NULL; }
	if (FT_New_Face(f->lib, path, index, &f->face)) {
		FT_Done_FreeType(f->lib);
		free(f);
		return NULL;
	}
	return f;
}

void pm_font_close(struct pm_font *f)
{
	FT_Done_FreeType(f->lib);	/* and its faces */
	free(f);
}

int pm_font_has(struct pm_font *f, uint32_t c) { return FT_Get_Char_Index(f->face, c) != 0; }

/* w and h: pixels per em across and down. bold: stems that much wider, in
 * 1/64 pixels. 0 when all went well. */
int pm_font_draw(struct pm_font *f, uint32_t c, int w, int h, int bold, int slant, struct pm_glyph *out)
{
	FT_GlyphSlot g = f->face->glyph;

	if (FT_Set_Pixel_Sizes(f->face, (FT_UInt)w, (FT_UInt)h)) return -1;
	if (FT_Load_Char(f->face, c, FT_LOAD_NO_BITMAP | FT_LOAD_FORCE_AUTOHINT | FT_LOAD_TARGET_NORMAL)) return -1;
	if (g->format == FT_GLYPH_FORMAT_OUTLINE) {
		if (bold) FT_Outline_EmboldenXY(&g->outline, bold, 0);
		if (slant) {
			FT_Matrix m = { 0x10000, 0x3000, 0, 0x10000 };
			FT_Outline_Transform(&g->outline, &m);
		}
	}
	if (FT_Render_Glyph(g, FT_RENDER_MODE_NORMAL) || g->bitmap.pixel_mode != FT_PIXEL_MODE_GRAY || g->bitmap.pitch < 0) return -1;
	out->map = g->bitmap.buffer;
	out->width = (int32_t)g->bitmap.width;
	out->rows = (int32_t)g->bitmap.rows;
	out->pitch = g->bitmap.pitch;
	out->left = g->bitmap_left;
	out->top = g->bitmap_top;
	out->advance = (int32_t)(g->advance.x >> 6);
	return 0;
}

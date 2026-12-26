/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 */
#ifndef RENKU_WINDOW_SHIM_H
#define RENKU_WINDOW_SHIM_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RenkuWindowHandle RenkuWindowHandle;

enum RenkuWindowFlags {
	RENKU_WINDOW_FLAG_TITLED         = 0,
	RENKU_WINDOW_FLAG_BORDERLESS     = 1 << 0,
	RENKU_WINDOW_FLAG_FLOATING       = 1 << 1,
	RENKU_WINDOW_FLAG_DESKBAR        = 1 << 2,
	RENKU_WINDOW_FLAG_ALL_WORKSPACES = 1 << 3,
	RENKU_WINDOW_FLAG_AVOID_FOCUS    = 1 << 4,
	RENKU_WINDOW_FLAG_MATCH_SCREEN   = 1 << 5,
	RENKU_WINDOW_FLAG_SHADOW         = 1 << 6,
};

enum RenkuEventKind {
	RENKU_EVENT_NONE             = 0,
	RENKU_EVENT_QUIT             = 1,
	RENKU_EVENT_RESIZED          = 2,
	RENKU_EVENT_MOUSE_MOVED      = 3,
	RENKU_EVENT_MOUSE_DOWN       = 4,
	RENKU_EVENT_MOUSE_UP         = 5,
	RENKU_EVENT_MOUSE_WHEEL      = 6,
	RENKU_EVENT_KEY_DOWN         = 7,
	RENKU_EVENT_KEY_UP           = 8,
	RENKU_EVENT_COLORS_UPDATED   = 9,
	RENKU_EVENT_DISPLAY_BOUNDARY = 10,
	RENKU_EVENT_ACTIVATED        = 11,
	RENKU_EVENT_MOUSE_EXITED     = 12,
};

typedef struct RenkuEvent {
	uint32_t kind;
	float    x;
	float    y;
	uint32_t width;
	uint32_t height;
	uint32_t buttons;
	uint32_t modifiers;
	uint32_t key_code;
	char     utf8[8];
} RenkuEvent;

int32_t renku_app_init(const char* signature);
int32_t renku_app_quit_requested(void);
void    renku_app_shutdown(void);

RenkuWindowHandle* renku_window_create(const char* title, uint32_t width,
	uint32_t height, uint32_t flags);
RenkuWindowHandle* renku_window_create_at(const char* title, float x, float y,
	uint32_t width, uint32_t height, uint32_t flags);
void    renku_window_destroy(RenkuWindowHandle* handle);
void    renku_window_set_title(RenkuWindowHandle* handle, const char* title);
void    renku_window_set_position(RenkuWindowHandle* handle, float x, float y);
void    renku_window_set_frame(RenkuWindowHandle* handle, float x, float y,
	uint32_t width, uint32_t height);
void    renku_window_set_visible(RenkuWindowHandle* handle, int32_t visible);
void    renku_window_set_always_on_top(RenkuWindowHandle* handle, int32_t on_top);
int32_t renku_window_poll_dropped_path(RenkuWindowHandle* handle,
	char* out_path, uint32_t out_cap);
int32_t renku_window_set_fullscreen(RenkuWindowHandle* handle, int32_t fullscreen);
int32_t renku_window_is_fullscreen(RenkuWindowHandle* handle);

int32_t renku_window_present_bgra(RenkuWindowHandle* handle,
	const uint8_t* pixels, uint32_t width, uint32_t height,
	uint32_t row_stride_bytes);

int32_t renku_window_set_3d_overlay(RenkuWindowHandle* handle,
	uint32_t scanout_token, uint32_t src_width, uint32_t src_height,
	uint32_t flags, int32_t* out_active);

int32_t renku_window_poll_event(RenkuWindowHandle* handle,
	RenkuEvent* out_event);

int32_t renku_window_query_mouse_screen(RenkuWindowHandle* handle,
	float* out_x, float* out_y, uint32_t* out_buttons);

/* kind: 0 = be_plain_font, 1 = be_bold_font, 2 = be_fixed_font */
int32_t renku_window_query_system_font(int32_t kind,
	char* out_family, uint32_t family_cap,
	char* out_style, uint32_t style_cap);

#ifdef __cplusplus
}
#endif

#endif /* RENKU_WINDOW_SHIM_H */

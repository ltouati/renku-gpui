/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 */
#ifndef RENKU_WINDOW_SHIM_H
#define RENKU_WINDOW_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RenkuWindowHandle RenkuWindowHandle;
typedef struct RenkuPrintJobHandle RenkuPrintJobHandle;

enum RenkuWindowFlags {
	RENKU_WINDOW_FLAG_TITLED         = 0,
	RENKU_WINDOW_FLAG_BORDERLESS     = 1 << 0,
	RENKU_WINDOW_FLAG_FLOATING       = 1 << 1,
	RENKU_WINDOW_FLAG_DESKBAR        = 1 << 2,
	RENKU_WINDOW_FLAG_ALL_WORKSPACES = 1 << 3,
	RENKU_WINDOW_FLAG_AVOID_FOCUS    = 1 << 4,
	RENKU_WINDOW_FLAG_MATCH_SCREEN   = 1 << 5,
	RENKU_WINDOW_FLAG_SHADOW         = 1 << 6,
	RENKU_WINDOW_FLAG_TRANSPARENT    = 1 << 7,
	RENKU_WINDOW_FLAG_SCALED_BACKING = 1 << 8,
	RENKU_WINDOW_FLAG_START_HIDDEN   = 1 << 9,
	RENKU_WINDOW_FLAG_ALLOW_OFFSCREEN = 1 << 10,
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
	RENKU_EVENT_FONTS_UPDATED    = 13,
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

typedef struct RenkuKitThemeRaw {
	uint32_t panel_bg;
	uint32_t panel_text;
	uint32_t doc_bg;
	uint32_t doc_text;
	uint32_t control_bg;
	uint32_t control_text;
	uint32_t control_border;
	uint32_t control_highlight;
	uint32_t control_mark;
	uint32_t navigation_base;
	uint32_t navigation_pulse;
	uint32_t shine;
	uint32_t shadow;
	uint32_t link_text;
	uint32_t link_hover;
	uint32_t link_visited;
	uint32_t link_active;
	uint32_t menu_bg;
	uint32_t menu_selected_bg;
	uint32_t menu_item_text;
	uint32_t menu_selected_item_text;
	uint32_t menu_selected_border;
	uint32_t list_bg;
	uint32_t list_selected_bg;
	uint32_t list_text;
	uint32_t list_selected_text;
	uint32_t scrollbar_thumb;
	uint32_t tooltip_bg;
	uint32_t tooltip_text;
	uint32_t status_bar;
	uint32_t success;
	uint32_t failure;
	uint32_t window_tab;
	uint32_t window_text;
	uint32_t window_inactive_tab;
	uint32_t window_inactive_text;
	uint32_t window_border;
	uint32_t window_inactive_border;
	float    plain_font_size;
	float    bold_font_size;
	float    fixed_font_size;
	float    menu_font_size;
	uint32_t double_arrows;
	uint32_t proportional;
	uint32_t knob_style;
	uint32_t min_knob_size;
	uint32_t zsnake;
	uint32_t control_look;
	uint32_t subpixel_antialiasing;
	uint32_t hinting_mode;
	uint32_t average_weight;
	uint32_t subpixel_ordering_regular;
} RenkuKitThemeRaw;

typedef struct RenkuDesktopLayoutRaw {
	float    screen_width;
	float    screen_height;
	int32_t  deskbar_location;
	float    deskbar_left;
	float    deskbar_top;
	float    deskbar_right;
	float    deskbar_bottom;
	uint32_t deskbar_expanded;
} RenkuDesktopLayoutRaw;

typedef struct RenkuPrintConfigOut {
	int32_t  first_page;
	int32_t  last_page;
	float    printable_width_pt;
	float    printable_height_pt;
	uint32_t x_dpi;
	uint32_t y_dpi;
} RenkuPrintConfigOut;

#ifdef __cplusplus
static_assert(sizeof(RenkuEvent) == 40, "RenkuEvent ABI size mismatch");
static_assert(alignof(RenkuEvent) == 4, "RenkuEvent ABI align mismatch");
static_assert(offsetof(RenkuEvent, x) == 4, "RenkuEvent::x offset mismatch");
static_assert(offsetof(RenkuEvent, width) == 12, "RenkuEvent::width offset mismatch");
static_assert(offsetof(RenkuEvent, key_code) == 28, "RenkuEvent::key_code offset mismatch");
static_assert(offsetof(RenkuEvent, utf8) == 32, "RenkuEvent::utf8 offset mismatch");
static_assert(sizeof(RenkuKitThemeRaw) == 208, "RenkuKitThemeRaw ABI size mismatch");
static_assert(alignof(RenkuKitThemeRaw) == 4, "RenkuKitThemeRaw ABI align mismatch");
static_assert(offsetof(RenkuKitThemeRaw, plain_font_size) == 152, "RenkuKitThemeRaw::plain_font_size offset mismatch");
static_assert(offsetof(RenkuKitThemeRaw, double_arrows) == 168, "RenkuKitThemeRaw::double_arrows offset mismatch");
static_assert(offsetof(RenkuKitThemeRaw, subpixel_antialiasing) == 192, "RenkuKitThemeRaw::subpixel_antialiasing offset mismatch");
static_assert(offsetof(RenkuKitThemeRaw, subpixel_ordering_regular) == 204, "RenkuKitThemeRaw::subpixel_ordering_regular offset mismatch");
static_assert(sizeof(RenkuDesktopLayoutRaw) == 32, "RenkuDesktopLayoutRaw ABI size mismatch");
static_assert(alignof(RenkuDesktopLayoutRaw) == 4, "RenkuDesktopLayoutRaw ABI align mismatch");
static_assert(offsetof(RenkuDesktopLayoutRaw, deskbar_location) == 8,
	"RenkuDesktopLayoutRaw::deskbar_location offset mismatch");
static_assert(offsetof(RenkuDesktopLayoutRaw, deskbar_expanded) == 28,
	"RenkuDesktopLayoutRaw::deskbar_expanded offset mismatch");
static_assert(sizeof(RenkuPrintConfigOut) == 24,
	"RenkuPrintConfigOut ABI size mismatch");
static_assert(alignof(RenkuPrintConfigOut) == 4,
	"RenkuPrintConfigOut ABI align mismatch");
static_assert(offsetof(RenkuPrintConfigOut, printable_width_pt) == 8,
	"RenkuPrintConfigOut::printable_width_pt offset mismatch");
static_assert(offsetof(RenkuPrintConfigOut, x_dpi) == 16,
	"RenkuPrintConfigOut::x_dpi offset mismatch");
#endif

int32_t renku_app_init(const char* signature);
int32_t renku_app_try_retain(void);
void    renku_app_release(void);
int32_t renku_app_quit_requested(void);
int32_t renku_app_poll_open_path(char* out_path, uint32_t out_cap);
typedef void (*RenkuWakeupCallback)(void* user_data);
void    renku_app_set_wakeup_callback(RenkuWakeupCallback callback,
	void* user_data);
void    renku_app_shutdown(void);

RenkuWindowHandle* renku_window_create(const char* title, uint32_t width,
	uint32_t height, uint32_t flags);
RenkuWindowHandle* renku_window_create_at(const char* title, float x, float y,
	uint32_t width, uint32_t height, uint32_t flags);
void    renku_window_destroy(RenkuWindowHandle* handle);
void    renku_window_set_title(RenkuWindowHandle* handle, const char* title);
void    renku_window_set_position(RenkuWindowHandle* handle, float x, float y);
void    renku_window_set_slide_position(RenkuWindowHandle* handle, float x, float y);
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

/* kind: 0 = be_plain_font, 1 = be_bold_font, 2 = be_fixed_font, 3 = menu_info font */
int32_t renku_window_query_system_font(int32_t kind,
	char* out_family, uint32_t family_cap,
	char* out_style, uint32_t style_cap);

int32_t renku_print_config_page(const char* job_name,
	const uint8_t* settings_in, uint32_t settings_in_len,
	uint8_t* settings_out, uint32_t settings_out_cap,
	uint32_t* settings_out_len);

int32_t renku_print_job_configure(const char* job_name,
	const uint8_t* settings_in, uint32_t settings_in_len,
	uint8_t* settings_out, uint32_t settings_out_cap,
	uint32_t* settings_out_len,
	RenkuPrintConfigOut* out_config,
	RenkuPrintJobHandle** out_handle);

int32_t renku_print_job_begin(RenkuPrintJobHandle* handle);

int32_t renku_print_job_spool_rgba(RenkuPrintJobHandle* handle,
	const uint8_t* rgba, uint32_t rgba_len, uint32_t width, uint32_t height,
	float dest_left, float dest_top, float dest_right, float dest_bottom);

int32_t renku_print_job_commit(RenkuPrintJobHandle* handle);

void    renku_print_job_destroy(RenkuPrintJobHandle* handle);

#ifdef __cplusplus
}
#endif

#endif /* RENKU_WINDOW_SHIM_H */

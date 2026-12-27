/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS / Haiku Interface Kit bridge for renku-kit:
 * - Reads live ui_color(...) palette, be_plain_font / be_bold_font sizes,
 *   and get_scroll_bar_info(&info).
 * - Loads native HVIF icons via BNodeInfo::GetTrackerIcon() into BGRA32.
 */

#include <Application.h>
#include <Bitmap.h>
#include <Clipboard.h>
#include <Deskbar.h>
#include <Entry.h>
#include <Font.h>
#include <IconUtils.h>
#include <InterfaceDefs.h>
#include <Message.h>
#include <Node.h>
#include <NodeInfo.h>
#include <Rect.h>
#include <Screen.h>

#include <cstdint>
#include <cstring>
#include <dlfcn.h>

struct RenkuKitThemeRaw {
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
	uint32_t list_bg;
	uint32_t list_selected_bg;
	uint32_t list_text;
	uint32_t list_selected_text;
	uint32_t scrollbar_thumb;
	float    plain_font_size;
	float    bold_font_size;
	uint32_t double_arrows;
	uint32_t proportional;
	uint32_t knob_style;
	uint32_t min_knob_size;
};

static uint32_t
rgb_to_u32(rgb_color c)
{
	return (static_cast<uint32_t>(c.red) << 16)
		| (static_cast<uint32_t>(c.green) << 8)
		| static_cast<uint32_t>(c.blue);
}

static rgb_color
u32_to_rgb(uint32_t c)
{
	rgb_color out = {
		static_cast<uint8>((c >> 16) & 0xff),
		static_cast<uint8>((c >> 8) & 0xff),
		static_cast<uint8>(c & 0xff),
		255,
	};
	return out;
}

struct RenkuDesktopLayoutRaw {
	float    screen_width;
	float    screen_height;
	int32_t  deskbar_location;
	float    deskbar_left;
	float    deskbar_top;
	float    deskbar_right;
	float    deskbar_bottom;
	uint32_t deskbar_expanded;
};

extern "C" int32_t
renku_kit_query_desktop_layout(RenkuDesktopLayoutRaw* out)
{
	if (out == nullptr || be_app == nullptr)
		return -1;

	BScreen screen(B_MAIN_SCREEN_ID);
	if (screen.IsValid()) {
		BRect sf = screen.Frame();
		out->screen_width = sf.Width() + 1.0f;
		out->screen_height = sf.Height() + 1.0f;
	} else {
		out->screen_width = 1280.0f;
		out->screen_height = 800.0f;
	}

	BDeskbar deskbar;
	bool expanded = true;
	out->deskbar_location = static_cast<int32_t>(deskbar.Location(&expanded));
	BRect df = deskbar.Frame();
	out->deskbar_left = df.left;
	out->deskbar_top = df.top;
	out->deskbar_right = df.right;
	out->deskbar_bottom = df.bottom;
	out->deskbar_expanded = expanded ? 1 : 0;
	return 0;
}

extern "C" int32_t
renku_kit_is_dark(void)
{
	if (be_app == nullptr)
		return 0;
	rgb_color text = ui_color(B_PANEL_TEXT_COLOR);
	rgb_color bg = ui_color(B_PANEL_BACKGROUND_COLOR);
	return (text.Brightness() > bg.Brightness()) ? 1 : 0;
}

extern "C" int32_t
renku_kit_get_appearance_mode(void)
{
	if (be_app == nullptr)
		return 0;

	typedef int32 (*UiAppearanceModeFn)(void);
	static UiAppearanceModeFn fn = reinterpret_cast<UiAppearanceModeFn>(
		dlsym(RTLD_DEFAULT, "_Z18ui_appearance_modev"));
	if (fn != nullptr) {
		int32 mode = fn();
		if (mode >= 0 && mode <= 2)
			return mode;
	}
	return renku_kit_is_dark();
}

extern "C" int32_t
renku_kit_set_appearance_mode(int32_t mode)
{
	if (be_app == nullptr || mode < 0 || mode > 2)
		return -1;

	typedef status_t (*SetUiAppearanceModeFn)(int32);
	static SetUiAppearanceModeFn fn = reinterpret_cast<SetUiAppearanceModeFn>(
		dlsym(RTLD_DEFAULT, "_Z22set_ui_appearance_mode15appearance_mode"));
	if (fn == nullptr)
		return -1;
	return (fn(mode) == B_OK) ? 0 : -1;
}

extern "C" int32_t
renku_kit_get_accent_color(uint32_t* out_rgb)
{
	if (out_rgb == nullptr || be_app == nullptr)
		return -1;

	typedef rgb_color (*UiAccentColorFn)(void);
	static UiAccentColorFn fn = reinterpret_cast<UiAccentColorFn>(
		dlsym(RTLD_DEFAULT, "_Z15ui_accent_colorv"));
	if (fn != nullptr) {
		*out_rgb = rgb_to_u32(fn());
		return 0;
	}
	*out_rgb = rgb_to_u32(ui_color(B_CONTROL_HIGHLIGHT_COLOR));
	return 0;
}

extern "C" int32_t
renku_kit_set_accent_color(uint32_t rgb)
{
	if (be_app == nullptr)
		return -1;

	typedef status_t (*SetUiAccentColorFn)(rgb_color);
	static SetUiAccentColorFn fn = reinterpret_cast<SetUiAccentColorFn>(
		dlsym(RTLD_DEFAULT, "_Z19set_ui_accent_color9rgb_color"));
	if (fn == nullptr)
		return -1;
	return (fn(u32_to_rgb(rgb)) == B_OK) ? 0 : -1;
}

extern "C" int32_t
renku_kit_apply_theme(const RenkuKitThemeRaw* theme, int32_t is_dark)
{
	if (theme == nullptr || be_app == nullptr)
		return -1;

	BMessage colors;
	const rgb_color panelBg = u32_to_rgb(theme->panel_bg);
	const rgb_color panelText = u32_to_rgb(theme->panel_text);
	const rgb_color highlight = u32_to_rgb(theme->control_highlight);

	colors.SetColor(ui_color_name(B_PANEL_BACKGROUND_COLOR), panelBg);
	colors.SetColor(ui_color_name(B_PANEL_TEXT_COLOR), panelText);
	colors.SetColor(ui_color_name(B_MENU_BACKGROUND_COLOR), panelBg);
	colors.SetColor(ui_color_name(B_MENU_ITEM_TEXT_COLOR), panelText);
	colors.SetColor(ui_color_name(B_MENU_SELECTED_BACKGROUND_COLOR),
		u32_to_rgb(theme->list_selected_bg));
	colors.SetColor(ui_color_name(B_MENU_SELECTED_ITEM_TEXT_COLOR),
		u32_to_rgb(theme->list_selected_text));
	colors.SetColor(ui_color_name(B_DOCUMENT_BACKGROUND_COLOR),
		u32_to_rgb(theme->doc_bg));
	colors.SetColor(ui_color_name(B_DOCUMENT_TEXT_COLOR),
		u32_to_rgb(theme->doc_text));
	colors.SetColor(ui_color_name(B_CONTROL_BACKGROUND_COLOR),
		u32_to_rgb(theme->control_bg));
	colors.SetColor(ui_color_name(B_CONTROL_TEXT_COLOR),
		u32_to_rgb(theme->control_text));
	colors.SetColor(ui_color_name(B_CONTROL_BORDER_COLOR),
		u32_to_rgb(theme->control_border));
	colors.SetColor(ui_color_name(B_CONTROL_HIGHLIGHT_COLOR), highlight);
	colors.SetColor(ui_color_name(B_CONTROL_MARK_COLOR),
		u32_to_rgb(theme->control_mark));
	colors.SetColor(ui_color_name(B_KEYBOARD_NAVIGATION_COLOR),
		u32_to_rgb(theme->navigation_base));
	colors.SetColor(ui_color_name(B_LIST_BACKGROUND_COLOR),
		u32_to_rgb(theme->list_bg));
	colors.SetColor(ui_color_name(B_LIST_SELECTED_BACKGROUND_COLOR),
		u32_to_rgb(theme->list_selected_bg));
	colors.SetColor(ui_color_name(B_LIST_ITEM_TEXT_COLOR),
		u32_to_rgb(theme->list_text));
	colors.SetColor(ui_color_name(B_LIST_SELECTED_ITEM_TEXT_COLOR),
		u32_to_rgb(theme->list_selected_text));
	colors.SetColor(ui_color_name(B_SCROLL_BAR_THUMB_COLOR),
		u32_to_rgb(theme->scrollbar_thumb));

	if (is_dark != 0) {
		colors.SetColor(ui_color_name(B_WINDOW_TAB_COLOR), highlight);
		colors.SetColor(ui_color_name(B_WINDOW_TEXT_COLOR), u32_to_rgb(0xffffff));
		colors.SetColor(ui_color_name(B_WINDOW_BORDER_COLOR),
			tint_color(panelBg, 0.75f));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TAB_COLOR),
			u32_to_rgb(0x3a3a3c));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TEXT_COLOR),
			u32_to_rgb(0xd0d0d0));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_BORDER_COLOR),
			u32_to_rgb(0x3a3a3c));
		colors.SetColor(ui_color_name(B_TOOL_TIP_BACKGROUND_COLOR),
			u32_to_rgb(0x3a3a3c));
		colors.SetColor(ui_color_name(B_TOOL_TIP_TEXT_COLOR),
			u32_to_rgb(0xf0f0f0));
	} else {
		colors.SetColor(ui_color_name(B_WINDOW_TAB_COLOR), u32_to_rgb(0xffcb00));
		colors.SetColor(ui_color_name(B_WINDOW_TEXT_COLOR), u32_to_rgb(0x000000));
		colors.SetColor(ui_color_name(B_WINDOW_BORDER_COLOR),
			u32_to_rgb(0xd8d8d8));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TAB_COLOR),
			u32_to_rgb(0xe8e8e8));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TEXT_COLOR),
			u32_to_rgb(0x505050));
		colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_BORDER_COLOR),
			u32_to_rgb(0xe8e8e8));
		colors.SetColor(ui_color_name(B_TOOL_TIP_BACKGROUND_COLOR),
			u32_to_rgb(0xffffd8));
		colors.SetColor(ui_color_name(B_TOOL_TIP_TEXT_COLOR),
			u32_to_rgb(0x000000));
	}

	set_ui_colors(&colors);
	return 0;
}

extern "C" int32_t
renku_kit_query_theme(RenkuKitThemeRaw* out)
{
	if (out == nullptr || be_app == nullptr)
		return -1;

	out->panel_bg = rgb_to_u32(ui_color(B_PANEL_BACKGROUND_COLOR));
	out->panel_text = rgb_to_u32(ui_color(B_PANEL_TEXT_COLOR));
	out->doc_bg = rgb_to_u32(ui_color(B_DOCUMENT_BACKGROUND_COLOR));
	out->doc_text = rgb_to_u32(ui_color(B_DOCUMENT_TEXT_COLOR));
	out->control_bg = rgb_to_u32(ui_color(B_CONTROL_BACKGROUND_COLOR));
	out->control_text = rgb_to_u32(ui_color(B_CONTROL_TEXT_COLOR));
	out->control_border = rgb_to_u32(ui_color(B_CONTROL_BORDER_COLOR));
	out->control_highlight = rgb_to_u32(ui_color(B_CONTROL_HIGHLIGHT_COLOR));
	out->control_mark = rgb_to_u32(ui_color(B_CONTROL_MARK_COLOR));
	out->navigation_base = rgb_to_u32(ui_color(B_KEYBOARD_NAVIGATION_COLOR));
	out->list_bg = rgb_to_u32(ui_color(B_LIST_BACKGROUND_COLOR));
	out->list_selected_bg = rgb_to_u32(ui_color(B_LIST_SELECTED_BACKGROUND_COLOR));
	out->list_text = rgb_to_u32(ui_color(B_LIST_ITEM_TEXT_COLOR));
	out->list_selected_text = rgb_to_u32(ui_color(B_LIST_SELECTED_ITEM_TEXT_COLOR));
	out->scrollbar_thumb = rgb_to_u32(ui_color(B_SCROLL_BAR_THUMB_COLOR));

	out->plain_font_size = (be_plain_font != nullptr) ? be_plain_font->Size() : 12.0f;
	out->bold_font_size = (be_bold_font != nullptr) ? be_bold_font->Size() : 12.0f;

	scroll_bar_info sbInfo = {};
	if (get_scroll_bar_info(&sbInfo) == B_OK) {
		out->double_arrows = sbInfo.double_arrows ? 1 : 0;
		out->proportional = sbInfo.proportional ? 1 : 0;
		out->knob_style = static_cast<uint32_t>(sbInfo.knob);
		out->min_knob_size = static_cast<uint32_t>(sbInfo.min_knob_size > 0 ? sbInfo.min_knob_size : 15);
	} else {
		out->double_arrows = 0;
		out->proportional = 1;
		out->knob_style = 1;
		out->min_knob_size = 15;
	}
	return 0;
}

static constexpr uint32_t kMaxIconSize = 512;

static bool
validate_icon_args(const char* name_or_path, uint32_t size, uint8_t* out_bgra,
	uint32_t out_len)
{
	if (be_app == nullptr || name_or_path == nullptr || out_bgra == nullptr
		|| size == 0 || size > kMaxIconSize) {
		return false;
	}
	uint64_t required = static_cast<uint64_t>(size) * static_cast<uint64_t>(size) * 4ULL;
	return static_cast<uint64_t>(out_len) >= required;
}

static int32_t
copy_bitmap_bgra(const BBitmap& bitmap, uint32_t size, uint8_t* out_bgra)
{
	const uint8_t* src = static_cast<const uint8_t*>(bitmap.Bits());
	int32 srcStride = bitmap.BytesPerRow();
	int32 bitsLen = bitmap.BitsLength();
	size_t dstStride = static_cast<size_t>(size) * 4U;
	if (src == nullptr || srcStride <= 0
		|| static_cast<size_t>(srcStride) < dstStride) {
		return -6;
	}
	uint64_t requiredSrc = static_cast<uint64_t>(size)
		* static_cast<uint64_t>(srcStride);
	if (bitsLen < 0 || static_cast<uint64_t>(bitsLen) < requiredSrc)
		return -6;

	size_t srcRowStride = static_cast<size_t>(srcStride);
	for (uint32_t y = 0; y < size; ++y) {
		std::memcpy(out_bgra + static_cast<size_t>(y) * dstStride,
			src + static_cast<size_t>(y) * srcRowStride, dstStride);
	}
	return 0;
}

extern "C" int32_t
renku_kit_load_icon_bgra(const char* path, uint32_t size, uint8_t* out_bgra,
	uint32_t out_len)
{
	if (!validate_icon_args(path, size, out_bgra, out_len))
		return -1;

	BEntry entry(path, true);
	if (entry.InitCheck() != B_OK || !entry.Exists())
		return -2;

	entry_ref ref;
	if (entry.GetRef(&ref) != B_OK)
		return -3;

	BBitmap bitmap(BRect(0, 0, static_cast<float>(size - 1),
		static_cast<float>(size - 1)), B_RGBA32);
	if (bitmap.InitCheck() != B_OK || bitmap.Bits() == nullptr
		|| bitmap.BitsLength() <= 0) {
		return -4;
	}

	std::memset(bitmap.Bits(), 0, static_cast<size_t>(bitmap.BitsLength()));
	status_t st = BNodeInfo::GetTrackerIcon(&ref, &bitmap,
		static_cast<icon_size>(size));
	if (st != B_OK) {
		BNode node(&ref);
		if (node.InitCheck() == B_OK) {
			BNodeInfo info(&node);
			st = info.GetTrackerIcon(&bitmap, static_cast<icon_size>(size));
		}
	}
	if (st != B_OK)
		return -5;

	return copy_bitmap_bgra(bitmap, size, out_bgra);
}

extern "C" int32_t
renku_kit_load_system_icon_bgra(const char* icon_name, uint32_t size,
	uint8_t* out_bgra, uint32_t out_len)
{
	if (!validate_icon_args(icon_name, size, out_bgra, out_len))
		return -1;

	BBitmap bitmap(BRect(0, 0, static_cast<float>(size - 1),
		static_cast<float>(size - 1)), B_RGBA32);
	if (bitmap.InitCheck() != B_OK || bitmap.Bits() == nullptr
		|| bitmap.BitsLength() <= 0) {
		return -2;
	}

	std::memset(bitmap.Bits(), 0, static_cast<size_t>(bitmap.BitsLength()));
	if (BIconUtils::GetSystemIcon(icon_name, &bitmap) != B_OK)
		return -3;

	return copy_bitmap_bgra(bitmap, size, out_bgra);
}

static constexpr uint32_t kMaxClipboardBytes = 4U * 1024U * 1024U;

extern "C" int32_t
renku_clipboard_set_text(const char* text, uint32_t len)
{
	if (be_app == nullptr || be_clipboard == nullptr || len > kMaxClipboardBytes)
		return -1;
	if (len > 0 && text == nullptr)
		return -1;
	if (!be_clipboard->Lock())
		return -2;

	status_t st = be_clipboard->Clear();
	if (st == B_OK) {
		BMessage* clip = be_clipboard->Data();
		if (clip != nullptr) {
			st = clip->AddData("text/plain", B_MIME_TYPE,
				len > 0 ? text : "", len);
			if (st == B_OK)
				st = be_clipboard->Commit();
		} else {
			st = B_ERROR;
		}
	}
	be_clipboard->Unlock();
	return st == B_OK ? 0 : -3;
}

extern "C" int32_t
renku_clipboard_get_text(char* out_buf, uint32_t out_cap, uint32_t* out_len)
{
	static constexpr uint32_t kMaxClipboardReadBytes = 4U * 1024U * 1024U;
	if (out_len != nullptr)
		*out_len = 0;
	if (be_app == nullptr || be_clipboard == nullptr || out_buf == nullptr
		|| out_cap == 0 || out_len == nullptr) {
		return -1;
	}
	if (!be_clipboard->Lock())
		return -2;

	int32_t rc = -3;
	BMessage* clip = be_clipboard->Data();
	if (clip != nullptr) {
		const void* data = nullptr;
		ssize_t size = 0;
		if (clip->FindData("text/plain", B_MIME_TYPE, &data, &size) == B_OK
			&& data != nullptr && size >= 0) {
			uint32_t totalLen = static_cast<uint32_t>(
				size > static_cast<ssize_t>(kMaxClipboardReadBytes)
					? kMaxClipboardReadBytes
					: size);
			uint32_t copyLen = totalLen > out_cap ? out_cap : totalLen;
			if (copyLen > 0)
				std::memcpy(out_buf, data, copyLen);
			*out_len = totalLen;
			rc = (totalLen > out_cap) ? 1 : 0;
		}
	}
	be_clipboard->Unlock();
	return rc;
}

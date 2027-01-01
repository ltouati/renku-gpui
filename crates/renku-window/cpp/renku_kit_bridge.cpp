/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS / Haiku Interface Kit bridge for renku-kit:
 * - Reads live ui_color(...) palette, be_plain_font / be_bold_font sizes,
 *   and get_scroll_bar_info(&info).
 * - Loads native HVIF icons via BNodeInfo::GetTrackerIcon() into BGRA32.
 */

#include "renku_window_shim.h"

#include <Application.h>
#include <Bitmap.h>
#include <Clipboard.h>
#include <Deskbar.h>
#include <Entry.h>
#include <Font.h>
#include <IconUtils.h>
#include <InterfaceDefs.h>
#include <Menu.h>
#include <Message.h>
#include <Node.h>
#include <NodeInfo.h>
#include <Rect.h>
#include <Screen.h>
#include <String.h>

#include <cstdint>
#include <cstring>
#include <dlfcn.h>
#include <type_traits>

namespace {

template <typename T, typename = void>
struct HasMenuZSnake : std::false_type {};

template <typename T>
struct HasMenuZSnake<T, std::void_t<decltype(std::declval<const T&>().zsnake)>>
	: std::true_type {};

static uint32_t
read_menu_zsnake(const menu_info& info)
{
	if constexpr (HasMenuZSnake<menu_info>::value) {
		return info.zsnake ? 1U : 0U;
	} else {
		return 0U;
	}
}

static uint32_t
query_control_look_style()
{
	typedef bool (*GetControlLookFn)(BString&);
	static GetControlLookFn fn = reinterpret_cast<GetControlLookFn>(
		dlsym(RTLD_DEFAULT, "_ZN8BPrivate16get_control_lookER7BString"));
	if (fn == nullptr)
		return 0U;
	BString path;
	if (!fn(path) || path.Length() == 0)
		return 0U;
	if (path.IFindFirst("Flat") >= 0)
		return 1U;
	if (path.IFindFirst("BeControlLook") >= 0 || path.EndsWith("/Be")
		|| path.ICompare("Be") == 0) {
		return 2U;
	}
	return 0U;
}

} // namespace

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
	colors.SetColor(ui_color_name(B_MENU_BACKGROUND_COLOR),
		u32_to_rgb(theme->menu_bg));
	colors.SetColor(ui_color_name(B_MENU_ITEM_TEXT_COLOR),
		u32_to_rgb(theme->menu_item_text));
	colors.SetColor(ui_color_name(B_MENU_SELECTED_BACKGROUND_COLOR),
		u32_to_rgb(theme->menu_selected_bg));
	colors.SetColor(ui_color_name(B_MENU_SELECTED_ITEM_TEXT_COLOR),
		u32_to_rgb(theme->menu_selected_item_text));
	colors.SetColor(ui_color_name(B_MENU_SELECTED_BORDER_COLOR),
		u32_to_rgb(theme->menu_selected_border));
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
	colors.SetColor(ui_color_name(B_NAVIGATION_PULSE_COLOR),
		u32_to_rgb(theme->navigation_pulse));
	colors.SetColor(ui_color_name(B_SHINE_COLOR), u32_to_rgb(theme->shine));
	colors.SetColor(ui_color_name(B_SHADOW_COLOR), u32_to_rgb(theme->shadow));
	colors.SetColor(ui_color_name(B_LINK_TEXT_COLOR),
		u32_to_rgb(theme->link_text));
	colors.SetColor(ui_color_name(B_LINK_HOVER_COLOR),
		u32_to_rgb(theme->link_hover));
	colors.SetColor(ui_color_name(B_LINK_VISITED_COLOR),
		u32_to_rgb(theme->link_visited));
	colors.SetColor(ui_color_name(B_LINK_ACTIVE_COLOR),
		u32_to_rgb(theme->link_active));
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
	colors.SetColor(ui_color_name(B_TOOL_TIP_BACKGROUND_COLOR),
		u32_to_rgb(theme->tooltip_bg));
	colors.SetColor(ui_color_name(B_TOOL_TIP_TEXT_COLOR),
		u32_to_rgb(theme->tooltip_text));
	colors.SetColor(ui_color_name(B_STATUS_BAR_COLOR),
		u32_to_rgb(theme->status_bar));
	colors.SetColor(ui_color_name(B_SUCCESS_COLOR),
		u32_to_rgb(theme->success));
	colors.SetColor(ui_color_name(B_FAILURE_COLOR),
		u32_to_rgb(theme->failure));
	colors.SetColor(ui_color_name(B_WINDOW_TAB_COLOR),
		u32_to_rgb(theme->window_tab));
	colors.SetColor(ui_color_name(B_WINDOW_TEXT_COLOR),
		u32_to_rgb(theme->window_text));
	colors.SetColor(ui_color_name(B_WINDOW_BORDER_COLOR),
		u32_to_rgb(theme->window_border));
	colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TAB_COLOR),
		u32_to_rgb(theme->window_inactive_tab));
	colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_TEXT_COLOR),
		u32_to_rgb(theme->window_inactive_text));
	colors.SetColor(ui_color_name(B_WINDOW_INACTIVE_BORDER_COLOR),
		u32_to_rgb(theme->window_inactive_border));
	(void)is_dark;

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
	out->navigation_pulse = rgb_to_u32(ui_color(B_NAVIGATION_PULSE_COLOR));
	out->shine = rgb_to_u32(ui_color(B_SHINE_COLOR));
	out->shadow = rgb_to_u32(ui_color(B_SHADOW_COLOR));
	out->link_text = rgb_to_u32(ui_color(B_LINK_TEXT_COLOR));
	out->link_hover = rgb_to_u32(ui_color(B_LINK_HOVER_COLOR));
	out->link_visited = rgb_to_u32(ui_color(B_LINK_VISITED_COLOR));
	out->link_active = rgb_to_u32(ui_color(B_LINK_ACTIVE_COLOR));
	out->menu_bg = rgb_to_u32(ui_color(B_MENU_BACKGROUND_COLOR));
	out->menu_selected_bg = rgb_to_u32(ui_color(B_MENU_SELECTED_BACKGROUND_COLOR));
	out->menu_item_text = rgb_to_u32(ui_color(B_MENU_ITEM_TEXT_COLOR));
	out->menu_selected_item_text = rgb_to_u32(ui_color(B_MENU_SELECTED_ITEM_TEXT_COLOR));
	out->menu_selected_border = rgb_to_u32(ui_color(B_MENU_SELECTED_BORDER_COLOR));
	out->list_bg = rgb_to_u32(ui_color(B_LIST_BACKGROUND_COLOR));
	out->list_selected_bg = rgb_to_u32(ui_color(B_LIST_SELECTED_BACKGROUND_COLOR));
	out->list_text = rgb_to_u32(ui_color(B_LIST_ITEM_TEXT_COLOR));
	out->list_selected_text = rgb_to_u32(ui_color(B_LIST_SELECTED_ITEM_TEXT_COLOR));
	out->scrollbar_thumb = rgb_to_u32(ui_color(B_SCROLL_BAR_THUMB_COLOR));
	out->tooltip_bg = rgb_to_u32(ui_color(B_TOOL_TIP_BACKGROUND_COLOR));
	out->tooltip_text = rgb_to_u32(ui_color(B_TOOL_TIP_TEXT_COLOR));
	out->status_bar = rgb_to_u32(ui_color(B_STATUS_BAR_COLOR));
	out->success = rgb_to_u32(ui_color(B_SUCCESS_COLOR));
	out->failure = rgb_to_u32(ui_color(B_FAILURE_COLOR));
	out->window_tab = rgb_to_u32(ui_color(B_WINDOW_TAB_COLOR));
	out->window_text = rgb_to_u32(ui_color(B_WINDOW_TEXT_COLOR));
	out->window_inactive_tab = rgb_to_u32(ui_color(B_WINDOW_INACTIVE_TAB_COLOR));
	out->window_inactive_text = rgb_to_u32(ui_color(B_WINDOW_INACTIVE_TEXT_COLOR));
	out->window_border = rgb_to_u32(ui_color(B_WINDOW_BORDER_COLOR));
	out->window_inactive_border = rgb_to_u32(ui_color(B_WINDOW_INACTIVE_BORDER_COLOR));

	out->plain_font_size = (be_plain_font != nullptr) ? be_plain_font->Size() : 12.0f;
	out->bold_font_size = (be_bold_font != nullptr) ? be_bold_font->Size() : 12.0f;
	out->fixed_font_size = (be_fixed_font != nullptr) ? be_fixed_font->Size() : 12.0f;

	menu_info menuInfo = {};
	if (get_menu_info(&menuInfo) == B_OK) {
		out->menu_font_size = (menuInfo.font_size > 0.0f)
			? menuInfo.font_size
			: out->plain_font_size;
		out->zsnake = read_menu_zsnake(menuInfo);
	} else {
		out->menu_font_size = out->plain_font_size;
		out->zsnake = 0;
	}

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

	out->control_look = query_control_look_style();

	// Antialiasing settings (resolved via dlsym so public sysroot builds cleanly)
	bool subpix = true;
	typedef status_t (*GetSubpixFn)(bool*);
	static GetSubpixFn getSubpix = reinterpret_cast<GetSubpixFn>(
		dlsym(RTLD_DEFAULT, "_Z25get_subpixel_antialiasingPb"));
	if (getSubpix != nullptr)
		getSubpix(&subpix);
	out->subpixel_antialiasing = subpix ? 1U : 0U;

	uint8 hinting = 1;
	typedef status_t (*GetHintingFn)(uint8*);
	static GetHintingFn getHinting = reinterpret_cast<GetHintingFn>(
		dlsym(RTLD_DEFAULT, "_Z16get_hinting_modePh"));
	if (getHinting != nullptr)
		getHinting(&hinting);
	out->hinting_mode = static_cast<uint32_t>(hinting);

	uint8 avgWeight = 120;
	typedef status_t (*GetAvgWeightFn)(uint8*);
	static GetAvgWeightFn getAvgWeight = reinterpret_cast<GetAvgWeightFn>(
		dlsym(RTLD_DEFAULT, "_Z18get_average_weightPh"));
	if (getAvgWeight != nullptr)
		getAvgWeight(&avgWeight);
	out->average_weight = static_cast<uint32_t>(avgWeight);

	bool subpixRegular = true;
	typedef status_t (*GetSubpixOrdFn)(bool*);
	static GetSubpixOrdFn getSubpixOrd = reinterpret_cast<GetSubpixOrdFn>(
		dlsym(RTLD_DEFAULT, "_Z32get_is_subpixel_ordering_regularPb"));
	if (getSubpixOrd != nullptr)
		getSubpixOrd(&subpixRegular);
	out->subpixel_ordering_regular = subpixRegular ? 1U : 0U;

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
		if (len > 0) {
			BMessage* clip = be_clipboard->Data();
			if (clip != nullptr) {
				st = clip->AddData("text/plain", B_MIME_TYPE, text, len);
			} else {
				st = B_ERROR;
			}
		}
		// Haiku BMessage::AddData rejects numBytes == 0 with B_BAD_VALUE;
		// committing after Clear() is the canonical way to wipe be_clipboard.
		if (st == B_OK)
			st = be_clipboard->Commit();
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

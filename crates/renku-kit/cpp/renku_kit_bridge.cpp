/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS / Haiku Interface Kit bridge for renku-kit:
 * - Reads live ui_color(...) palette, be_plain_font / be_bold_font sizes,
 *   and get_scroll_bar_info(&info).
 * - Loads native HVIF icons via BNodeInfo::GetTrackerIcon() into BGRA32.
 */

#include <Bitmap.h>
#include <Entry.h>
#include <Font.h>
#include <IconUtils.h>
#include <InterfaceDefs.h>
#include <Node.h>
#include <NodeInfo.h>
#include <Rect.h>

#include <cstdint>
#include <cstring>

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

extern "C" int32_t
renku_kit_query_theme(RenkuKitThemeRaw* out)
{
	if (out == nullptr)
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
	if (name_or_path == nullptr || out_bgra == nullptr || size == 0
		|| size > kMaxIconSize) {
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

// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#ifndef RENKU_WINDOW_REVEAL_POLICY_H
#define RENKU_WINDOW_REVEAL_POLICY_H

#include <cmath>

namespace renku_win {

static constexpr float kOffscreenRevealMarginPx = 64.0f;
static constexpr float kMaxRevealScreenCoord = 32768.0f;

// Determines whether a window's first Show() should pre-blit its prepared
// fallback BBitmap off-screen at positive X = (screen_right + 64) before
// moving atomically onto its final on-screen coordinates. This eliminates
// 1-frame uninitialized/white WindowBuffer flashes on composited desktops.
static inline bool
should_offscreen_preblit_on_reveal(bool has_been_shown,
	bool has_fallback_bitmap, bool screen_valid, float screen_right,
	float* out_offscreen_x)
{
	if (has_been_shown || !has_fallback_bitmap || !screen_valid
		|| !std::isfinite(screen_right) || screen_right < 0.0f
		|| screen_right > kMaxRevealScreenCoord) {
		return false;
	}
	if (out_offscreen_x != nullptr)
		*out_offscreen_x = screen_right + kOffscreenRevealMarginPx;
	return true;
}

// Borderless overlays (Mission Control, SpotLight, Capture, Deskbar, popovers)
// and per-pixel transparent windows must never fill B_PANEL_BACKGROUND_COLOR
// (#D8D8D8 bright grey/white in Light Theme) before or between presents.
static inline bool
should_fill_panel_fallback(bool is_transparent, bool is_borderless,
	bool has_ever_presented)
{
	return !is_transparent && !is_borderless && !has_ever_presented;
}

static inline bool
should_fill_resize_margin(bool is_transparent, bool is_borderless)
{
	return !is_transparent && !is_borderless;
}

// Suppress screen-boundary transition events while a window is still hidden or
// performing its initial off-screen pre-blit reveal.
static inline bool
should_check_screen_boundary(bool has_been_shown, bool screen_valid)
{
	return has_been_shown && screen_valid;
}

} // namespace renku_win

#endif // RENKU_WINDOW_REVEAL_POLICY_H

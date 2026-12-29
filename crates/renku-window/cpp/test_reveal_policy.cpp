// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

#include "reveal_policy.h"

#include <cmath>
#include <cstdio>
#include <limits>

#define CHECK(expr)                                                            \
	do {                                                                       \
		if (!(expr)) {                                                         \
			std::fprintf(stderr, "FAIL at %s:%d: %s\n", __FILE__, __LINE__,    \
				#expr);                                                        \
			return 1;                                                          \
		}                                                                      \
	} while (0)

int
main()
{
	using renku_win::should_check_screen_boundary;
	using renku_win::should_fill_panel_fallback;
	using renku_win::should_fill_resize_margin;
	using renku_win::should_offscreen_preblit_on_reveal;

	// First reveal with prepared fallback bitmap and valid 2880x1800 screen pre-blits off-screen.
	float off_x = -1.0f;
	CHECK(should_offscreen_preblit_on_reveal(false, true, true, 2879.0f, &off_x));
	CHECK(std::fabs(off_x - 2943.0f) < 0.01f);

	// Already-shown windows, underlay-only reveals without bitmap, or invalid screens skip pre-blit.
	CHECK(!should_offscreen_preblit_on_reveal(true, true, true, 2879.0f, &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, false, true, 2879.0f, &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, true, false, 2879.0f, &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, true, true, -1.0f, &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, true, true,
		std::numeric_limits<float>::quiet_NaN(), &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, true, true,
		std::numeric_limits<float>::infinity(), &off_x));
	CHECK(!should_offscreen_preblit_on_reveal(false, true, true, 50000.0f, &off_x));

	// Borderless overlays & transparent surfaces must never flash B_PANEL_BACKGROUND_COLOR.
	CHECK(!should_fill_panel_fallback(false, true, false));
	CHECK(!should_fill_panel_fallback(true, false, false));
	CHECK(!should_fill_panel_fallback(false, false, true));
	CHECK(should_fill_panel_fallback(false, false, false));

	CHECK(!should_fill_resize_margin(false, true));
	CHECK(!should_fill_resize_margin(true, false));
	CHECK(should_fill_resize_margin(false, false));

	// Screen boundary checks stay suppressed until after initial reveal completes.
	CHECK(!should_check_screen_boundary(false, true));
	CHECK(!should_check_screen_boundary(true, false));
	CHECK(should_check_screen_boundary(true, true));

	std::printf("OK: all reveal_policy tests passed\n");
	return 0;
}

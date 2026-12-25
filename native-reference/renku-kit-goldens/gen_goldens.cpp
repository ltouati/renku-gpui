// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Generates 24 per-widget native Haiku golden PPM snapshots at exact fixed
// rects covering every Interface Kit widget and feature/state combination
// (normal, default, pressed, focused, disabled, on/off, 0%/68%/100%).

#include <Application.h>
#include <Bitmap.h>
#include <ControlLook.h>
#include <InterfaceDefs.h>
#include <Rect.h>
#include <Slider.h>
#include <TabView.h>
#include <View.h>

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <string>
#include <sys/stat.h>

static bool
WritePPM(const std::string& path, BBitmap* bmp)
{
	int w = bmp->Bounds().IntegerWidth() + 1;
	int h = bmp->Bounds().IntegerHeight() + 1;
	FILE* f = fopen(path.c_str(), "wb");
	if (f == nullptr)
		return false;
	fprintf(f, "P6\n%d %d\n255\n", w, h);
	const uint8_t* bits = static_cast<const uint8_t*>(bmp->Bits());
	int32 stride = bmp->BytesPerRow();
	for (int y = 0; y < h; ++y) {
		const uint8_t* row = bits + y * stride;
		for (int x = 0; x < w; ++x) {
			uint8_t rgb[3] = { row[x * 4 + 2], row[x * 4 + 1], row[x * 4 + 0] };
			fwrite(rgb, 1, 3, f);
		}
	}
	fclose(f);
	return true;
}

static void
RenderWidget(const std::string& dir, const char* name, int w, int h,
	std::function<void(BView*, BRect)> drawFn)
{
	BRect bounds(0, 0, static_cast<float>(w - 1), static_cast<float>(h - 1));
	BBitmap bmp(bounds, B_RGBA32, true);
	BView* view = new BView(bounds, name, B_FOLLOW_NONE, B_WILL_DRAW);
	bmp.Lock();
	bmp.AddChild(view);
	rgb_color panelBg = ui_color(B_PANEL_BACKGROUND_COLOR);
	view->SetViewColor(panelBg);
	view->SetLowColor(panelBg);
	view->SetHighColor(panelBg);
	view->FillRect(bounds);
	drawFn(view, bounds);
	view->Sync();
	bmp.Unlock();
	std::string outPath = dir + "/" + name + ".ppm";
	WritePPM(outPath, &bmp);
	printf("  [golden] %s (%dx%d)\n", name, w, h);
}

int
main(int argc, char** argv)
{
	std::string outDir = (argc > 1) ? argv[1] : "/tmp/renku_goldens";
	mkdir(outDir.c_str(), 0755);

	BApplication app("application/x-vnd.RenkuOS-KitGoldens");
	rgb_color panelBg = ui_color(B_PANEL_BACKGROUND_COLOR);
	rgb_color ctrlBg = ui_color(B_CONTROL_BACKGROUND_COLOR);
	rgb_color docBg = ui_color(B_DOCUMENT_BACKGROUND_COLOR);

	// ---- BButton states ----
	RenderWidget(outDir, "button_standard", 111, 44, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawButtonFrame(v, r, b, ctrlBg, panelBg, 0);
		be_control_look->DrawButtonBackground(v, r, b, ctrlBg, 0);
	});
	RenderWidget(outDir, "button_default", 117, 50, [&](BView* v, BRect b) {
		BRect r(b);
		uint32 fl = BControlLook::B_DEFAULT_BUTTON;
		be_control_look->DrawButtonFrame(v, r, b, ctrlBg, panelBg, fl);
		be_control_look->DrawButtonBackground(v, r, b, ctrlBg, fl);
	});
	RenderWidget(outDir, "button_pressed", 111, 44, [&](BView* v, BRect b) {
		BRect r(b);
		uint32 fl = BControlLook::B_ACTIVATED;
		be_control_look->DrawButtonFrame(v, r, b, ctrlBg, panelBg, fl);
		be_control_look->DrawButtonBackground(v, r, b, ctrlBg, fl);
	});
	RenderWidget(outDir, "button_focused", 111, 44, [&](BView* v, BRect b) {
		BRect r(b);
		uint32 fl = BControlLook::B_FOCUSED;
		be_control_look->DrawButtonFrame(v, r, b, ctrlBg, panelBg, fl);
		be_control_look->DrawButtonBackground(v, r, b, ctrlBg, fl);
	});
	RenderWidget(outDir, "button_disabled", 111, 44, [&](BView* v, BRect b) {
		BRect r(b);
		uint32 fl = BControlLook::B_DISABLED;
		be_control_look->DrawButtonFrame(v, r, b, ctrlBg, panelBg, fl);
		be_control_look->DrawButtonBackground(v, r, b, ctrlBg, fl);
	});

	// ---- BCheckBox states ----
	RenderWidget(outDir, "checkbox_off", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawCheckBox(v, r, b, panelBg, 0);
	});
	RenderWidget(outDir, "checkbox_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawCheckBox(v, r, b, panelBg, BControlLook::B_ACTIVATED);
	});
	RenderWidget(outDir, "checkbox_disabled_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawCheckBox(v, r, b, panelBg,
			BControlLook::B_ACTIVATED | BControlLook::B_DISABLED);
	});

	// ---- BRadioButton states ----
	RenderWidget(outDir, "radio_off", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawRadioButton(v, r, b, panelBg, 0);
	});
	RenderWidget(outDir, "radio_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawRadioButton(v, r, b, panelBg, BControlLook::B_ACTIVATED);
	});
	RenderWidget(outDir, "radio_disabled_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawRadioButton(v, r, b, panelBg,
			BControlLook::B_ACTIVATED | BControlLook::B_DISABLED);
	});

	// ---- BSlider states ----
	auto drawSlider = [&](BView* v, BRect b, float frac, uint32 fl) {
		float thumbW = 17.0f;
		float thumbH = 14.0f;
		float barY = floorf((thumbH - 6.0f) * 0.5f);
		BRect barRect(0.0f, barY, b.right, barY + 5.0f);
		float thumbX = floorf((b.Width() - thumbW) * frac);
		rgb_color leftFill = { 0, 0, 0, 255 };
		rgb_color rightFill = tint_color(panelBg, B_DARKEN_1_TINT);
		BRect leftUpd(barRect.left, barRect.top, thumbX + thumbW * 0.5f, barRect.bottom);
		BRect rightUpd(thumbX + thumbW * 0.5f, barRect.top, barRect.right, barRect.bottom);
		be_control_look->DrawSliderBar(v, barRect, leftUpd, panelBg, leftFill, fl, B_HORIZONTAL);
		be_control_look->DrawSliderBar(v, barRect, rightUpd, panelBg, rightFill, fl, B_HORIZONTAL);
		BRect hashRect(barRect.left + 4.0f, thumbH + 2.0f, barRect.right - 4.0f, b.bottom);
		be_control_look->DrawSliderHashMarks(v, hashRect, b, panelBg, 11,
			B_HASH_MARKS_BOTTOM, fl, B_HORIZONTAL);
		BRect thumbRect(thumbX, 0.0f, thumbX + thumbW - 1.0f, thumbH - 1.0f);
		be_control_look->DrawSliderThumb(v, thumbRect, b, ctrlBg, fl, B_HORIZONTAL);
	};
	RenderWidget(outDir, "slider_65", 300, 24, [&](BView* v, BRect b) {
		drawSlider(v, b, 0.65f, 0);
	});
	RenderWidget(outDir, "slider_disabled", 300, 24, [&](BView* v, BRect b) {
		drawSlider(v, b, 0.65f, BControlLook::B_DISABLED);
	});

	// ---- BStatusBar states (0%, 68%, 100%) ----
	rgb_color barCol = ui_color(B_STATUS_BAR_COLOR);
	RenderWidget(outDir, "statusbar_0", 300, 29, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawStatusBar(v, r, b, panelBg, barCol, 0.0f);
	});
	RenderWidget(outDir, "statusbar_68", 300, 29, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawStatusBar(v, r, b, panelBg, barCol, floorf(b.Width() * 0.68f));
	});
	RenderWidget(outDir, "statusbar_100", 300, 29, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawStatusBar(v, r, b, panelBg, barCol, b.right + 1.0f);
	});

	// ---- BTabView states ----
	RenderWidget(outDir, "tab_active", 140, 36, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawActiveTab(v, r, b, panelBg, 0,
			BControlLook::B_ALL_BORDERS, BTabView::kTopSide);
	});
	RenderWidget(outDir, "tab_inactive", 140, 36, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawInactiveTab(v, r, b, panelBg, 0,
			BControlLook::B_ALL_BORDERS, BTabView::kTopSide);
	});

	// ---- BMenuField states ----
	RenderWidget(outDir, "menufield_normal", 220, 34, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawMenuFieldFrame(v, r, b, ctrlBg, panelBg, 0);
		be_control_look->DrawMenuFieldBackground(v, r, b, ctrlBg, true, 0);
	});
	RenderWidget(outDir, "menufield_disabled", 220, 34, [&](BView* v, BRect b) {
		BRect r(b);
		uint32 fl = BControlLook::B_DISABLED;
		be_control_look->DrawMenuFieldFrame(v, r, b, ctrlBg, panelBg, fl);
		be_control_look->DrawMenuFieldBackground(v, r, b, ctrlBg, true, fl);
	});

	// ---- BTextControl states ----
	RenderWidget(outDir, "textcontrol_normal", 300, 32, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawTextControlBorder(v, r, b, panelBg, 0);
		v->SetHighColor(docBg);
		v->FillRect(r);
	});
	RenderWidget(outDir, "textcontrol_focused", 300, 32, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawTextControlBorder(v, r, b, panelBg, BControlLook::B_FOCUSED);
		v->SetHighColor(docBg);
		v->FillRect(r);
	});
	RenderWidget(outDir, "textcontrol_disabled", 300, 32, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawTextControlBorder(v, r, b, panelBg, BControlLook::B_DISABLED);
		v->SetHighColor(tint_color(panelBg, 0.55));
		v->FillRect(r);
	});

	// ---- BSeparatorView ----
	RenderWidget(outDir, "separator_horizontal", 220, 2, [&](BView* v, BRect b) {
		v->SetHighColor(tint_color(panelBg, 1.24));
		v->StrokeLine(BPoint(b.left, 0), BPoint(b.right, 0));
		v->SetHighColor(tint_color(panelBg, 0.55));
		v->StrokeLine(BPoint(b.left, 1), BPoint(b.right, 1));
	});
	RenderWidget(outDir, "separator_vertical", 2, 60, [&](BView* v, BRect b) {
		v->SetHighColor(tint_color(panelBg, 1.24));
		v->StrokeLine(BPoint(0, b.top), BPoint(0, b.bottom));
		v->SetHighColor(tint_color(panelBg, 0.55));
		v->StrokeLine(BPoint(1, b.top), BPoint(1, b.bottom));
	});

	// ---- BMenuBar ----
	RenderWidget(outDir, "menubar_normal", 300, 28, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawMenuBarBackground(v, r, b, panelBg, 0,
			BControlLook::B_TOP_BORDER | BControlLook::B_BOTTOM_BORDER);
	});

	// ---- BBox (DrawGroupFrame) ----
	RenderWidget(outDir, "groupframe_box", 220, 60, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawGroupFrame(v, r, b, panelBg);
	});

	// ---- BSplitView (DrawSplitter) ----
	RenderWidget(outDir, "splitter_vertical", 7, 60, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawSplitter(v, r, b, panelBg, B_HORIZONTAL, 0, 0);
	});
	RenderWidget(outDir, "splitter_horizontal", 120, 7, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawSplitter(v, r, b, panelBg, B_VERTICAL, 0, 0);
	});

	// ---- BScrollView (DrawScrollViewFrame) ----
	RenderWidget(outDir, "scrollview_fancy", 180, 60, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawScrollViewFrame(v, r, b, BRect(), BRect(),
			panelBg, B_FANCY_BORDER, 0);
		v->SetHighColor(docBg);
		v->FillRect(r);
	});
	RenderWidget(outDir, "scrollview_focused", 180, 60, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawScrollViewFrame(v, r, b, BRect(), BRect(),
			panelBg, B_FANCY_BORDER, BControlLook::B_FOCUSED);
		v->SetHighColor(docBg);
		v->FillRect(r);
	});

	// ---- BSlider with fill color ----
	RenderWidget(outDir, "slider_fill_blue", 300, 24, [&](BView* v, BRect b) {
		float thumbW = 17.0f;
		float thumbH = 14.0f;
		float barY = floorf((thumbH - 6.0f) * 0.5f);
		BRect barRect(0.0f, barY, b.right, barY + 5.0f);
		float thumbX = floorf((b.Width() - thumbW) * 0.65f);
		be_control_look->DrawSliderBar(v, barRect, b, panelBg, barCol, panelBg,
			0.65f, 0, B_HORIZONTAL);
		BRect hashRect(barRect.left + 4.0f, thumbH + 2.0f, barRect.right - 4.0f, b.bottom);
		be_control_look->DrawSliderHashMarks(v, hashRect, b, panelBg, 11,
			B_HASH_MARKS_BOTTOM, 0, B_HORIZONTAL);
		BRect thumbRect(thumbX, 0.0f, thumbX + thumbW - 1.0f, thumbH - 1.0f);
		be_control_look->DrawSliderThumb(v, thumbRect, b, ctrlBg, 0, B_HORIZONTAL);
	});

	return 0;
}

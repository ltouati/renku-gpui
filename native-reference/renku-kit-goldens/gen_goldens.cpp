// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Generates per-widget native Haiku golden PPM snapshots at exact fixed rects
// using live `be_control_look->Draw*()` for isolated pixel-by-pixel comparison
// against pure-GPUI `renku-kit` widgets.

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

	RenderWidget(outDir, "checkbox_off", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawCheckBox(v, r, b, panelBg, 0);
	});

	RenderWidget(outDir, "checkbox_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawCheckBox(v, r, b, panelBg, BControlLook::B_ACTIVATED);
	});

	RenderWidget(outDir, "radio_off", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawRadioButton(v, r, b, panelBg, 0);
	});

	RenderWidget(outDir, "radio_on", 20, 20, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawRadioButton(v, r, b, panelBg, BControlLook::B_ACTIVATED);
	});

	RenderWidget(outDir, "slider_65", 300, 24, [&](BView* v, BRect b) {
		float thumbW = 17.0f;
		float thumbH = 14.0f;
		float barY = floorf((thumbH - 6.0f) * 0.5f);
		BRect barRect(0.0f, barY, b.right, barY + 5.0f);
		float thumbX = floorf((b.Width() - thumbW) * 0.65f);
		rgb_color leftFill = { 0, 0, 0, 255 };
		rgb_color rightFill = tint_color(panelBg, B_DARKEN_1_TINT);
		BRect leftUpd(barRect.left, barRect.top, thumbX + thumbW * 0.5f, barRect.bottom);
		BRect rightUpd(thumbX + thumbW * 0.5f, barRect.top, barRect.right, barRect.bottom);
		be_control_look->DrawSliderBar(v, barRect, leftUpd, panelBg, leftFill, 0, B_HORIZONTAL);
		be_control_look->DrawSliderBar(v, barRect, rightUpd, panelBg, rightFill, 0, B_HORIZONTAL);
		BRect hashRect(barRect.left + 4.0f, thumbH + 2.0f, barRect.right - 4.0f, b.bottom);
		be_control_look->DrawSliderHashMarks(v, hashRect, b, panelBg, 11,
			B_HASH_MARKS_BOTTOM, 0, B_HORIZONTAL);
		BRect thumbRect(thumbX, 0.0f, thumbX + thumbW - 1.0f, thumbH - 1.0f);
		be_control_look->DrawSliderThumb(v, thumbRect, b, ctrlBg, 0, B_HORIZONTAL);
	});

	RenderWidget(outDir, "statusbar_68", 300, 29, [&](BView* v, BRect b) {
		BRect r(b);
		rgb_color barCol = ui_color(B_STATUS_BAR_COLOR);
		float pos = floorf(b.Width() * 0.68f);
		be_control_look->DrawStatusBar(v, r, b, panelBg, barCol, pos);
	});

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

	RenderWidget(outDir, "menufield", 220, 34, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawMenuFieldFrame(v, r, b, ctrlBg, panelBg, 0);
		be_control_look->DrawMenuFieldBackground(v, r, b, ctrlBg, true, 0);
	});

	RenderWidget(outDir, "textcontrol_focused", 300, 32, [&](BView* v, BRect b) {
		BRect r(b);
		be_control_look->DrawTextControlBorder(v, r, b, panelBg,
			BControlLook::B_FOCUSED);
		v->SetHighColor(docBg);
		v->FillRect(r);
	});

	return 0;
}

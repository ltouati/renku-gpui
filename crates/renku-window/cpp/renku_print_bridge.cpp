/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native Haiku BPrintJob bridge for renku-window:
 * - Auto-starts print_server if not yet running.
 * - Exposes Page Setup (ConfigPage) with flattened BMessage persistence.
 * - Exposes multi-page raster printing (ConfigJob -> BeginJob ->
 *   offscreen BBitmap/BView DrawView + SpoolPage -> CommitJob).
 */

#include "renku_window_shim.h"

#include <Application.h>
#include <Bitmap.h>
#include <Message.h>
#include <Messenger.h>
#include <PrintJob.h>
#include <Rect.h>
#include <Roster.h>
#include <View.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <new>
#include <unistd.h>

static constexpr const char* kPrintServerSignature = "application/x-vnd.Be-PSRV";
static constexpr uint32_t kMaxPrintSettingsBytes = 64U * 1024U;
static constexpr uint32_t kMaxPrintPageDim = 8192U;
static constexpr float kMaxCanvasPt = 4096.0f;

struct RenkuPrintJobHandle {
	BPrintJob* job;
	float      printable_w;
	float      printable_h;
	bool       begun;
	bool       committed;
};

namespace {

bool
is_print_server_ready()
{
	BMessenger psrv(kPrintServerSignature);
	if (!psrv.IsValid())
		return false;
	BMessage query('pgcp');
	BMessage reply;
	return psrv.SendMessage(&query, &reply, 500000, 500000) == B_OK;
}

bool
ensure_print_server_running()
{
	if (be_app == nullptr)
		return false;

	if (is_print_server_ready())
		return true;

	if (be_roster != nullptr) {
		status_t st = be_roster->Launch(kPrintServerSignature);
		if (st != B_OK && st != B_ALREADY_RUNNING)
			return false;
	}

	for (int attempt = 0; attempt < 30; ++attempt) {
		usleep(50000);
		if (is_print_server_ready())
			return true;
	}
	return false;
}

BMessage*
unflatten_settings(const uint8_t* data, uint32_t len)
{
	if (data == nullptr || len == 0 || len > kMaxPrintSettingsBytes)
		return nullptr;

	BMessage* msg = new (std::nothrow) BMessage();
	if (msg == nullptr)
		return nullptr;

	if (msg->Unflatten(reinterpret_cast<const char*>(data)) != B_OK) {
		delete msg;
		return nullptr;
	}
	return msg;
}

int32_t
flatten_settings(BMessage* msg, uint8_t* out_buf, uint32_t out_cap,
	uint32_t* out_len)
{
	if (out_len != nullptr)
		*out_len = 0;
	if (msg == nullptr || out_buf == nullptr || out_cap == 0 || out_len == nullptr)
		return -1;

	ssize_t flatSize = msg->FlattenedSize();
	if (flatSize <= 0 || flatSize > static_cast<ssize_t>(kMaxPrintSettingsBytes)
		|| flatSize > static_cast<ssize_t>(out_cap)) {
		return -2;
	}

	if (msg->Flatten(reinterpret_cast<char*>(out_buf), flatSize) != B_OK)
		return -3;

	*out_len = static_cast<uint32_t>(flatSize);
	return 0;
}

class PrintBitmapView final : public BView {
public:
	PrintBitmapView(BRect frame, const BBitmap* source, BRect destRect)
		:
		BView(frame, "renku_print_page", B_FOLLOW_NONE, B_WILL_DRAW),
		fSource(source),
		fDestRect(destRect)
	{
		SetViewColor(255, 255, 255, 255);
	}

	void Draw(BRect /*updateRect*/) override
	{
		SetHighColor(255, 255, 255, 255);
		FillRect(Bounds());
		if (fSource != nullptr && fSource->IsValid()) {
			SetDrawingMode(B_OP_COPY);
			DrawBitmap(fSource, fSource->Bounds(), fDestRect);
		}
	}

private:
	const BBitmap* fSource;
	BRect          fDestRect;
};

}	// namespace

extern "C" int32_t
renku_print_config_page(const char* job_name,
	const uint8_t* settings_in, uint32_t settings_in_len,
	uint8_t* settings_out, uint32_t settings_out_cap,
	uint32_t* settings_out_len)
{
	if (settings_out_len != nullptr)
		*settings_out_len = 0;
	if (job_name == nullptr || job_name[0] == '\0'
		|| settings_out == nullptr || settings_out_cap == 0
		|| settings_out_len == nullptr) {
		return -1;
	}
	if (!ensure_print_server_running())
		return -2;

	BPrintJob job(job_name);
	if (settings_in != nullptr && settings_in_len > 0) {
		BMessage* restored = unflatten_settings(settings_in, settings_in_len);
		if (restored != nullptr)
			job.SetSettings(restored);
	}

	if (job.ConfigPage() != B_OK)
		return 1; // Cancelled by user

	BMessage* updated = job.Settings();
	if (updated == nullptr)
		return -3;

	int32_t rc = flatten_settings(updated, settings_out, settings_out_cap,
		settings_out_len);
	delete updated;
	return rc == 0 ? 0 : -4;
}

extern "C" int32_t
renku_print_job_configure(const char* job_name,
	const uint8_t* settings_in, uint32_t settings_in_len,
	uint8_t* settings_out, uint32_t settings_out_cap,
	uint32_t* settings_out_len,
	RenkuPrintConfigOut* out_config,
	RenkuPrintJobHandle** out_handle)
{
	if (settings_out_len != nullptr)
		*settings_out_len = 0;
	if (out_handle != nullptr)
		*out_handle = nullptr;
	if (job_name == nullptr || job_name[0] == '\0'
		|| settings_out == nullptr || settings_out_cap == 0
		|| settings_out_len == nullptr || out_config == nullptr
		|| out_handle == nullptr) {
		return -1;
	}
	if (!ensure_print_server_running())
		return -2;

	BPrintJob* job = new (std::nothrow) BPrintJob(job_name);
	if (job == nullptr)
		return -3;

	if (settings_in != nullptr && settings_in_len > 0) {
		BMessage* restored = unflatten_settings(settings_in, settings_in_len);
		if (restored != nullptr)
			job->SetSettings(restored);
	}

	if (job->ConfigJob() != B_OK) {
		delete job;
		return 1; // Cancelled by user
	}

	BMessage* updated = job->Settings();
	if (updated != nullptr) {
		(void)flatten_settings(updated, settings_out, settings_out_cap,
			settings_out_len);
		delete updated;
	}

	BRect printable = job->PrintableRect();
	float pw = printable.Width() + 1.0f;
	float ph = printable.Height() + 1.0f;
	if (!std::isfinite(pw) || pw < 1.0f)
		pw = 576.0f;
	if (!std::isfinite(ph) || ph < 1.0f)
		ph = 756.0f;
	pw = std::min(pw, kMaxCanvasPt);
	ph = std::min(ph, kMaxCanvasPt);

	int32 xdpi = 300;
	int32 ydpi = 300;
	job->GetResolution(&xdpi, &ydpi);

	out_config->first_page = job->FirstPage();
	out_config->last_page = job->LastPage();
	out_config->printable_width_pt = pw;
	out_config->printable_height_pt = ph;
	out_config->x_dpi = xdpi > 0 ? static_cast<uint32_t>(xdpi) : 300U;
	out_config->y_dpi = ydpi > 0 ? static_cast<uint32_t>(ydpi) : 300U;

	RenkuPrintJobHandle* handle = new (std::nothrow) RenkuPrintJobHandle();
	if (handle == nullptr) {
		delete job;
		return -4;
	}
	handle->job = job;
	handle->printable_w = pw;
	handle->printable_h = ph;
	handle->begun = false;
	handle->committed = false;

	*out_handle = handle;
	return 0;
}

extern "C" int32_t
renku_print_job_begin(RenkuPrintJobHandle* handle)
{
	if (handle == nullptr || handle->job == nullptr || handle->begun
		|| handle->committed) {
		return -1;
	}
	handle->job->BeginJob();
	if (!handle->job->CanContinue())
		return -2;
	handle->begun = true;
	return 0;
}

extern "C" int32_t
renku_print_job_spool_rgba(RenkuPrintJobHandle* handle,
	const uint8_t* rgba, uint32_t width, uint32_t height,
	float dest_left, float dest_top, float dest_right, float dest_bottom)
{
	if (handle == nullptr || handle->job == nullptr || !handle->begun
		|| handle->committed || rgba == nullptr) {
		return -1;
	}
	if (width == 0 || height == 0 || width > kMaxPrintPageDim
		|| height > kMaxPrintPageDim) {
		return -2;
	}
	if (!std::isfinite(dest_left) || !std::isfinite(dest_top)
		|| !std::isfinite(dest_right) || !std::isfinite(dest_bottom)
		|| dest_right <= dest_left || dest_bottom <= dest_top) {
		return -3;
	}
	if (!handle->job->CanContinue())
		return -4;

	BRect srcBounds(0.0f, 0.0f, static_cast<float>(width - 1),
		static_cast<float>(height - 1));
	BBitmap srcBitmap(srcBounds, B_RGBA32);
	if (srcBitmap.InitCheck() != B_OK || srcBitmap.Bits() == nullptr)
		return -5;

	uint8_t* dstBase = static_cast<uint8_t*>(srcBitmap.Bits());
	int32 dstStride = srcBitmap.BytesPerRow();
	if (dstStride < static_cast<int32>(width * 4U))
		return -6;

	// Convert RGBA8888 (pre-composited onto white paper) to Haiku little-endian B_RGBA32 (BGRA).
	for (uint32_t y = 0; y < height; ++y) {
		const uint8_t* srcRow = rgba + static_cast<size_t>(y) * width * 4U;
		uint8_t* dstRow = dstBase + static_cast<size_t>(y) * static_cast<size_t>(dstStride);
		for (uint32_t x = 0; x < width; ++x) {
			uint32_t a = srcRow[x * 4 + 3];
			uint32_t inv = 255U - a;
			uint8_t r = static_cast<uint8_t>((static_cast<uint32_t>(srcRow[x * 4 + 0]) * a + 255U * inv + 127U) / 255U);
			uint8_t g = static_cast<uint8_t>((static_cast<uint32_t>(srcRow[x * 4 + 1]) * a + 255U * inv + 127U) / 255U);
			uint8_t b = static_cast<uint8_t>((static_cast<uint32_t>(srcRow[x * 4 + 2]) * a + 255U * inv + 127U) / 255U);
			dstRow[x * 4 + 0] = b;
			dstRow[x * 4 + 1] = g;
			dstRow[x * 4 + 2] = r;
			dstRow[x * 4 + 3] = 255U;
		}
	}

	float cw = std::clamp(handle->printable_w, 1.0f, kMaxCanvasPt);
	float ch = std::clamp(handle->printable_h, 1.0f, kMaxCanvasPt);
	BRect canvasBounds(0.0f, 0.0f, cw - 1.0f, ch - 1.0f);
	BBitmap canvas(canvasBounds, B_RGBA32, true);
	if (canvas.InitCheck() != B_OK)
		return -7;

	BRect destRect(
		dest_left,
		dest_top,
		std::max(dest_left, dest_right - 1.0f),
		std::max(dest_top, dest_bottom - 1.0f));

	PrintBitmapView* view = new (std::nothrow) PrintBitmapView(
		canvasBounds, &srcBitmap, destRect);
	if (view == nullptr)
		return -8;

	if (!canvas.Lock()) {
		delete view;
		return -9;
	}
	canvas.AddChild(view);
	canvas.Unlock();

	handle->job->DrawView(view, canvasBounds, BPoint(0.0f, 0.0f));
	handle->job->SpoolPage();

	if (canvas.Lock()) {
		canvas.RemoveChild(view);
		canvas.Unlock();
	}
	delete view;

	return handle->job->CanContinue() ? 0 : -10;
}

extern "C" int32_t
renku_print_job_commit(RenkuPrintJobHandle* handle)
{
	if (handle == nullptr || handle->job == nullptr || !handle->begun
		|| handle->committed) {
		return -1;
	}
	if (!handle->job->CanContinue())
		return -2;

	handle->job->CommitJob();
	handle->committed = true;
	return 0;
}

extern "C" void
renku_print_job_destroy(RenkuPrintJobHandle* handle)
{
	if (handle == nullptr)
		return;
	if (handle->job != nullptr) {
		if (handle->begun && !handle->committed)
			handle->job->CancelJob();
		delete handle->job;
		handle->job = nullptr;
	}
	delete handle;
}

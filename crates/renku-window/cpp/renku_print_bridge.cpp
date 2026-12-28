/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native Haiku BPrintJob bridge for renku-window:
 * - Pins the BApplication lifecycle via renku_app_try_retain / release.
 * - Auto-starts print_server if not yet running and verifies responsiveness.
 * - Exposes Page Setup (ConfigPage) with length-bounded BMessage persistence.
 * - Exposes multi-page raster printing (ConfigJob -> BeginJob ->
 *   offscreen BBitmap/BView DrawView + SpoolPage -> CommitJob).
 */

#include "renku_window_shim.h"

#include <Application.h>
#include <Bitmap.h>
#include <DataIO.h>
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
#include <string>
#include <unistd.h>

static constexpr const char* kPrintServerSignature = "application/x-vnd.Be-PSRV";
static constexpr uint32 kPsrvGetActivePrinter = 'pgcp';
static constexpr uint32_t kMaxPrintSettingsBytes = 64U * 1024U;
static constexpr uint32_t kMaxPrintPageDim = 8192U;
static constexpr size_t kMaxJobNameBytes = 64U;
static constexpr float kMaxCanvasPt = 4096.0f;

struct RenkuPrintJobHandle {
	BPrintJob* job;
	float      printable_w;
	float      printable_h;
	uint32_t   spooled_pages;
	bool       begun;
	bool       committed;
	bool       app_retained;
};

namespace {

class AppRetainGuard {
public:
	AppRetainGuard()
		:
		fRetained(renku_app_try_retain() != 0)
	{
	}

	~AppRetainGuard()
	{
		if (fRetained)
			renku_app_release();
	}

	bool IsValid() const { return fRetained; }

	bool ReleaseOwnership()
	{
		bool was = fRetained;
		fRetained = false;
		return was;
	}

private:
	bool fRetained;
};

std::string
sanitize_job_name(const char* raw)
{
	if (raw == nullptr)
		return "Document";

	std::string out;
	out.reserve(kMaxJobNameBytes);
	const unsigned char* p = reinterpret_cast<const unsigned char*>(raw);
	size_t i = 0;

	// Trim leading whitespace and dots so spool filenames cannot start with "." or "..".
	while (p[i] != '\0' && (p[i] <= 0x20U || p[i] == '.'))
		++i;

	while (p[i] != '\0') {
		unsigned char c = p[i];
		if (c < 0x80U) {
			++i;
			if (c < 0x20U || c == 0x7fU)
				continue;
			char mapped = (c == '/' || c == '\\' || c == ':')
				? '_'
				: static_cast<char>(c);
			if (out.size() + 1U > kMaxJobNameBytes)
				break;
			out.push_back(mapped);
		} else {
			size_t seqLen = 1U;
			if ((c & 0xE0U) == 0xC0U)
				seqLen = 2U;
			else if ((c & 0xF0U) == 0xE0U)
				seqLen = 3U;
			else if ((c & 0xF8U) == 0xF0U)
				seqLen = 4U;

			bool valid = true;
			for (size_t k = 1U; k < seqLen; ++k) {
				if (p[i + k] == '\0' || (p[i + k] & 0xC0U) != 0x80U) {
					valid = false;
					break;
				}
			}
			if (!valid) {
				++i;
				continue;
			}
			if (out.size() + seqLen > kMaxJobNameBytes)
				break;
			out.append(reinterpret_cast<const char*>(p + i), seqLen);
			i += seqLen;
		}
	}

	while (!out.empty() && static_cast<unsigned char>(out.back()) <= 0x20U)
		out.pop_back();

	if (out.empty())
		return "Document";
	return out;
}

bool
is_print_server_ready()
{
	BMessenger psrv(kPrintServerSignature);
	if (!psrv.IsValid())
		return false;
	BMessage query(kPsrvGetActivePrinter);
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

	if (be_roster == nullptr)
		return false;

	status_t st = be_roster->Launch(kPrintServerSignature);
	if (st != B_OK && st != B_ALREADY_RUNNING)
		return false;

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
	if (data == nullptr || len < sizeof(uint32_t) || len > kMaxPrintSettingsBytes)
		return nullptr;

	BMessage* msg = new (std::nothrow) BMessage();
	if (msg == nullptr)
		return nullptr;

	// Use length-bounded BMemoryIO to guarantee Unflatten never reads past `len`.
	BMemoryIO io(data, static_cast<size_t>(len));
	if (msg->Unflatten(&io) != B_OK) {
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
	AppRetainGuard appGuard;
	if (!appGuard.IsValid() || !ensure_print_server_running())
		return -2;

	std::string safeName = sanitize_job_name(job_name);
	BPrintJob job(safeName.c_str());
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
	AppRetainGuard appGuard;
	if (!appGuard.IsValid() || !ensure_print_server_running())
		return -2;

	std::string safeName = sanitize_job_name(job_name);
	BPrintJob* job = new (std::nothrow) BPrintJob(safeName.c_str());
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

	int32 xdpi = 300;
	int32 ydpi = 300;
	BMessage* updated = job->Settings();
	if (updated != nullptr) {
		int64 rawX = 0;
		int64 rawY = 0;
		if (updated->FindInt64("xres", &rawX) == B_OK
			&& rawX >= 72 && rawX <= 2400) {
			xdpi = static_cast<int32>(rawX);
		}
		if (updated->FindInt64("yres", &rawY) == B_OK
			&& rawY >= 72 && rawY <= 2400) {
			ydpi = static_cast<int32>(rawY);
		}
		if (flatten_settings(updated, settings_out, settings_out_cap,
				settings_out_len) != 0) {
			*settings_out_len = 0;
		}
		delete updated;
	} else {
		int32 qx = 0;
		int32 qy = 0;
		job->GetResolution(&qx, &qy);
		if (qx >= 72 && qx <= 2400)
			xdpi = qx;
		if (qy >= 72 && qy <= 2400)
			ydpi = qy;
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

	out_config->first_page = job->FirstPage();
	out_config->last_page = job->LastPage();
	out_config->printable_width_pt = pw;
	out_config->printable_height_pt = ph;
	out_config->x_dpi = static_cast<uint32_t>(xdpi);
	out_config->y_dpi = static_cast<uint32_t>(ydpi);

	RenkuPrintJobHandle* handle = new (std::nothrow) RenkuPrintJobHandle();
	if (handle == nullptr) {
		delete job;
		return -4;
	}
	handle->job = job;
	handle->printable_w = pw;
	handle->printable_h = ph;
	handle->spooled_pages = 0;
	handle->begun = false;
	handle->committed = false;
	handle->app_retained = appGuard.ReleaseOwnership();

	*out_handle = handle;
	return 0;
}

extern "C" int32_t
renku_print_job_begin(RenkuPrintJobHandle* handle)
{
	if (handle == nullptr || handle->job == nullptr || be_app == nullptr
		|| handle->begun || handle->committed) {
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
	const uint8_t* rgba, uint32_t rgba_len, uint32_t width, uint32_t height,
	float dest_left, float dest_top, float dest_right, float dest_bottom)
{
	if (handle == nullptr || handle->job == nullptr || be_app == nullptr
		|| !handle->begun || handle->committed || rgba == nullptr) {
		return -1;
	}
	if (width == 0 || height == 0 || width > kMaxPrintPageDim
		|| height > kMaxPrintPageDim) {
		return -2;
	}
	size_t expectedBytes = static_cast<size_t>(width) * height * 4U;
	if (static_cast<size_t>(rgba_len) != expectedBytes)
		return -2;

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
	size_t minBits = static_cast<size_t>(height)
		* static_cast<size_t>(dstStride);
	if (static_cast<size_t>(srcBitmap.BitsLength()) < minBits)
		return -6;

	// Convert RGBA8888 (pre-composited onto white) to little-endian B_RGBA32.
	for (uint32_t y = 0; y < height; ++y) {
		const uint8_t* srcRow = rgba + static_cast<size_t>(y) * width * 4U;
		uint8_t* dstRow = dstBase
			+ static_cast<size_t>(y) * static_cast<size_t>(dstStride);
		for (uint32_t x = 0; x < width; ++x) {
			uint32_t a = srcRow[x * 4 + 3];
			uint32_t inv = 255U - a;
			uint32_t r = (srcRow[x * 4 + 0] * a + 255U * inv + 127U) / 255U;
			uint32_t g = (srcRow[x * 4 + 1] * a + 255U * inv + 127U) / 255U;
			uint32_t b = (srcRow[x * 4 + 2] * a + 255U * inv + 127U) / 255U;
			dstRow[x * 4 + 0] = static_cast<uint8_t>(b);
			dstRow[x * 4 + 1] = static_cast<uint8_t>(g);
			dstRow[x * 4 + 2] = static_cast<uint8_t>(r);
			dstRow[x * 4 + 3] = 255U;
		}
	}

	float cw = std::clamp(handle->printable_w, 1.0f, kMaxCanvasPt);
	float ch = std::clamp(handle->printable_h, 1.0f, kMaxCanvasPt);
	BRect canvasBounds(0.0f, 0.0f, cw - 1.0f, ch - 1.0f);
	BBitmap canvas(canvasBounds, B_RGBA32, true);
	if (canvas.InitCheck() != B_OK)
		return -7;

	float cl = std::clamp(dest_left, 0.0f, cw);
	float ct = std::clamp(dest_top, 0.0f, ch);
	float cr = std::clamp(dest_right, cl, cw);
	float cb = std::clamp(dest_bottom, ct, ch);
	BRect destRect(cl, ct, std::max(cl, cr - 1.0f), std::max(ct, cb - 1.0f));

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

	// Only delete `view` if it was detached; otherwise ~BBitmap() owns it.
	if (canvas.Lock()) {
		bool removed = canvas.RemoveChild(view);
		canvas.Unlock();
		if (removed)
			delete view;
	}

	if (!handle->job->CanContinue())
		return -10;

	handle->spooled_pages++;
	return 0;
}

extern "C" int32_t
renku_print_job_commit(RenkuPrintJobHandle* handle)
{
	if (handle == nullptr || handle->job == nullptr || be_app == nullptr
		|| !handle->begun || handle->committed) {
		return -1;
	}
	if (handle->spooled_pages == 0)
		return -3;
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
	bool retained = handle->app_retained;
	if (handle->job != nullptr) {
		if (handle->begun && !handle->committed)
			handle->job->CancelJob();
		delete handle->job;
		handle->job = nullptr;
	}
	delete handle;
	if (retained)
		renku_app_release();
}

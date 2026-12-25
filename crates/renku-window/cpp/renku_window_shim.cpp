/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 */

#include "renku_window_shim.h"

#include <Application.h>
#include <Bitmap.h>
#include <Font.h>
#include <Locker.h>
#include <Message.h>
#include <OS.h>
#include <Screen.h>
#include <View.h>
#include <Window.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <deque>
#include <dlfcn.h>


namespace {

static BApplication* sApp = nullptr;
static thread_id sAppThread = -1;
static sem_id sAppReadySem = -1;
static std::atomic<bool> sAppQuitting{false};
static char sAppSignature[128] = "application/x-vnd.RenkuOS-GPUI";

static int32
app_looper_entry(void* /*arg*/)
{
	sApp = new BApplication(sAppSignature);
	release_sem(sAppReadySem);
	sApp->Run();
	delete sApp;
	sApp = nullptr;
	return 0;
}

class RenkuSurfaceView : public BView {
public:
	RenkuSurfaceView(BRect frame, bool borderless,
		std::deque<RenkuEvent>* queue, BLocker* lock)
		:
		BView(frame, "renku_gpui_surface", B_FOLLOW_ALL,
			B_WILL_DRAW | B_FRAME_EVENTS | B_FULL_UPDATE_ON_RESIZE),
		fBitmap(nullptr),
		fQueue(queue),
		fQueueLock(lock),
		fBorderless(borderless),
		fDragMode(0)
	{
		SetViewColor(B_TRANSPARENT_COLOR);
	}

	~RenkuSurfaceView() override
	{
		delete fBitmap;
	}

	status_t PresentBGRA(const uint8_t* pixels, uint32_t width,
		uint32_t height, uint32_t rowStride)
	{
		if (pixels == nullptr || width == 0 || height == 0)
			return B_BAD_VALUE;
		if (rowStride < width * 4)
			return B_BAD_VALUE;

		if (fBitmap == nullptr
			|| static_cast<uint32_t>(fBitmap->Bounds().IntegerWidth() + 1) != width
			|| static_cast<uint32_t>(fBitmap->Bounds().IntegerHeight() + 1) != height) {
			delete fBitmap;
			fBitmap = new BBitmap(BRect(0, 0, width - 1, height - 1), B_RGB32);
			if (fBitmap->InitCheck() != B_OK) {
				delete fBitmap;
				fBitmap = nullptr;
				return B_NO_MEMORY;
			}
		}

		uint8_t* dst = static_cast<uint8_t*>(fBitmap->Bits());
		int32 dstStride = fBitmap->BytesPerRow();
		uint32_t copyBytes = std::min<uint32_t>(width * 4,
			static_cast<uint32_t>(dstStride));
		for (uint32_t y = 0; y < height; ++y) {
			std::memcpy(dst + static_cast<size_t>(y) * dstStride,
				pixels + static_cast<size_t>(y) * rowStride, copyBytes);
		}

		Invalidate();
		return B_OK;
	}

	void Draw(BRect updateRect) override
	{
		if (fBitmap != nullptr) {
			DrawBitmap(fBitmap, updateRect, updateRect);
		} else {
			SetHighColor(51, 102, 152, 255);
			FillRect(updateRect);
		}
	}

	void FrameResized(float newWidth, float newHeight) override
	{
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_RESIZED;
		ev.width = static_cast<uint32_t>(std::max(1.0f, newWidth + 1.0f));
		ev.height = static_cast<uint32_t>(std::max(1.0f, newHeight + 1.0f));
		_PushEvent(ev);
	}

	void MessageReceived(BMessage* message) override
	{
		if (message->what == B_MOUSE_WHEEL_CHANGED) {
			float dx = 0.0f;
			float dy = 0.0f;
			message->FindFloat("be:wheel_delta_x", &dx);
			message->FindFloat("be:wheel_delta_y", &dy);
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_MOUSE_WHEEL;
			ev.x = dx;
			ev.y = dy;
			_PushEvent(ev);
			return;
		}
		BView::MessageReceived(message);
	}

	void MouseMoved(BPoint where, uint32 /*code*/, const BMessage* /*drag*/) override
	{
		if (fDragMode != 0 && Window() != nullptr) {
			BPoint screenPt = ConvertToScreen(where);
			float dx = screenPt.x - fDragStartScreen.x;
			float dy = screenPt.y - fDragStartScreen.y;
			if (fDragMode == 1) {
				Window()->MoveTo(fDragStartFrame.left + dx,
					fDragStartFrame.top + dy);
			} else if (fDragMode == 2) {
				float newW = std::max(560.0f, fDragStartFrame.Width() + dx);
				float newH = std::max(360.0f, fDragStartFrame.Height() + dy);
				Window()->ResizeTo(newW, newH);
			}
			return;
		}
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_MOUSE_MOVED;
		ev.x = where.x;
		ev.y = where.y;
		_PushEvent(ev);
	}

	void MouseDown(BPoint where) override
	{
		MakeFocus(true);
		int32 buttons = 0;
		int32 clicks = 1;
		int32 mods = 0;
		if (Window() != nullptr && Window()->CurrentMessage() != nullptr) {
			Window()->CurrentMessage()->FindInt32("buttons", &buttons);
			Window()->CurrentMessage()->FindInt32("clicks", &clicks);
			Window()->CurrentMessage()->FindInt32("modifiers", &mods);
		}

		if (fBorderless && (buttons & B_PRIMARY_MOUSE_BUTTON) != 0
			&& Window() != nullptr) {
			BRect b = Bounds();
			bool inResizeGrip = where.x >= b.right - 16.0f
				&& where.y >= b.bottom - 16.0f;
			bool inTopDragBar = where.y <= 12.0f;

			if (inResizeGrip) {
				fDragMode = 2;
				fDragStartScreen = ConvertToScreen(where);
				fDragStartFrame = Window()->Frame();
				SetMouseEventMask(B_POINTER_EVENTS, B_NO_POINTER_HISTORY);
				return;
			}
			if (inTopDragBar) {
				fDragMode = 1;
				fDragStartScreen = ConvertToScreen(where);
				fDragStartFrame = Window()->Frame();
				SetMouseEventMask(B_POINTER_EVENTS, B_NO_POINTER_HISTORY);
				return;
			}
		}

		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_MOUSE_DOWN;
		ev.x = where.x;
		ev.y = where.y;
		ev.buttons = static_cast<uint32_t>(buttons);
		ev.modifiers = static_cast<uint32_t>(mods);
		ev.key_code = static_cast<uint32_t>(clicks > 0 ? clicks : 1);
		_PushEvent(ev);
	}

	void MouseUp(BPoint where) override
	{
		if (fDragMode != 0) {
			fDragMode = 0;
			return;
		}
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_MOUSE_UP;
		ev.x = where.x;
		ev.y = where.y;
		_PushEvent(ev);
	}

	void KeyDown(const char* bytes, int32 numBytes) override
	{
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_KEY_DOWN;
		if (bytes != nullptr && numBytes > 0) {
			size_t n = std::min<size_t>(static_cast<size_t>(numBytes),
				sizeof(ev.utf8) - 1);
			std::memcpy(ev.utf8, bytes, n);
		}
		if (Window() != nullptr && Window()->CurrentMessage() != nullptr) {
			int32 key = 0;
			int32 mods = 0;
			Window()->CurrentMessage()->FindInt32("key", &key);
			Window()->CurrentMessage()->FindInt32("modifiers", &mods);
			ev.key_code = static_cast<uint32_t>(key);
			ev.modifiers = static_cast<uint32_t>(mods);
		}
		_PushEvent(ev);
	}

private:
	void _PushEvent(const RenkuEvent& ev)
	{
		if (fQueueLock->Lock()) {
			if (fQueue->size() < 256)
				fQueue->push_back(ev);
			fQueueLock->Unlock();
		}
	}

	BBitmap* fBitmap;
	std::deque<RenkuEvent>* fQueue;
	BLocker* fQueueLock;
	bool fBorderless;
	int fDragMode;
	BPoint fDragStartScreen;
	BRect fDragStartFrame;
};

class RenkuHostWindow : public BWindow {
public:
	RenkuHostWindow(BRect frame, const char* title, window_look look,
		window_feel feel, std::deque<RenkuEvent>* queue, BLocker* lock)
		:
		BWindow(frame, title, look, feel, B_ASYNCHRONOUS_CONTROLS),
		fQueue(queue),
		fQueueLock(lock)
	{
		bool borderless = (look == B_NO_BORDER_WINDOW_LOOK);
		fView = new RenkuSurfaceView(Bounds(), borderless, queue, lock);
		AddChild(fView);
		fView->MakeFocus(true);
	}

	RenkuSurfaceView* SurfaceView() const { return fView; }

	void WindowActivated(bool active) override
	{
		BWindow::WindowActivated(active);
		if (active && fView != nullptr)
			fView->MakeFocus(true);
	}

	void DispatchMessage(BMessage* message, BHandler* handler) override
	{
		if (message != nullptr && message->what == B_KEY_DOWN) {
			int32 key = 0;
			const char* bytes = nullptr;
			message->FindInt32("key", &key);
			message->FindString("bytes", &bytes);
			if (key == 0x01 || (bytes != nullptr && bytes[0] == B_ESCAPE)) {
				RenkuEvent ev = {};
				ev.kind = RENKU_EVENT_QUIT;
				if (fQueueLock->Lock()) {
					fQueue->push_back(ev);
					fQueueLock->Unlock();
				}
				return;
			}
		}
		BWindow::DispatchMessage(message, handler);
	}

	bool QuitRequested() override
	{
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_QUIT;
		if (fQueueLock->Lock()) {
			fQueue->push_back(ev);
			fQueueLock->Unlock();
		}
		if (sAppQuitting.load(std::memory_order_acquire))
			return true;
		return false;
	}

private:
	RenkuSurfaceView* fView;
	std::deque<RenkuEvent>* fQueue;
	BLocker* fQueueLock;
};

} // namespace

struct RenkuWindowHandle {
	RenkuHostWindow*       window;
	std::deque<RenkuEvent> events;
	BLocker                eventLock;
};

extern "C" {

int32_t
renku_app_init(const char* signature)
{
	if (sApp != nullptr)
		return 0;
	if (signature != nullptr && signature[0] != '\0') {
		std::strncpy(sAppSignature, signature, sizeof(sAppSignature) - 1);
		sAppSignature[sizeof(sAppSignature) - 1] = '\0';
	}
	sAppReadySem = create_sem(0, "renku_gpui_app_ready");
	if (sAppReadySem < B_OK)
		return -1;
	sAppThread = spawn_thread(app_looper_entry, "renku_gpui_app",
		B_NORMAL_PRIORITY, nullptr);
	if (sAppThread < B_OK) {
		delete_sem(sAppReadySem);
		sAppReadySem = -1;
		return -1;
	}
	resume_thread(sAppThread);
	acquire_sem(sAppReadySem);
	delete_sem(sAppReadySem);
	sAppReadySem = -1;
	return sApp != nullptr ? 0 : -1;
}

void
renku_app_shutdown(void)
{
	if (sAppThread < 0)
		return;
	sAppQuitting.store(true, std::memory_order_release);
	if (sApp != nullptr)
		sApp->PostMessage(B_QUIT_REQUESTED);
	status_t exitCode = 0;
	wait_for_thread(sAppThread, &exitCode);
	sAppThread = -1;
	sAppQuitting.store(false, std::memory_order_release);
}

RenkuWindowHandle*
renku_window_create(const char* title, uint32_t width, uint32_t height,
	uint32_t flags)
{
	if (width == 0 || height == 0)
		return nullptr;

	RenkuWindowHandle* handle = new RenkuWindowHandle();
	window_look look = (flags & RENKU_WINDOW_FLAG_BORDERLESS)
		? B_NO_BORDER_WINDOW_LOOK
		: B_TITLED_WINDOW_LOOK;
	window_feel feel = (flags & RENKU_WINDOW_FLAG_FLOATING)
		? B_FLOATING_ALL_WINDOW_FEEL
		: B_NORMAL_WINDOW_FEEL;

	float left = 120.0f;
	float top = 100.0f;
	if ((flags & RENKU_WINDOW_FLAG_BORDERLESS) != 0) {
		BScreen screen(B_MAIN_SCREEN_ID);
		if (screen.IsValid()) {
			BRect sf = screen.Frame();
			float sw = sf.Width() + 1.0f;
			float sh = sf.Height() + 1.0f;
			left = std::max(0.0f, sf.left + (sw - static_cast<float>(width)) * 0.5f);
			top = std::max(0.0f, sf.top + sh * 0.21f);
		}
	}

	BRect frame(left, top, left + static_cast<float>(width) - 1.0f,
		top + static_cast<float>(height) - 1.0f);
	handle->window = new RenkuHostWindow(frame,
		title != nullptr ? title : "RenkuOS GPUI", look, feel,
		&handle->events, &handle->eventLock);
	handle->window->Show();
	if (handle->window->Lock()) {
		handle->window->Activate(true);
		handle->window->SurfaceView()->MakeFocus(true);
		handle->window->Unlock();
	}
	return handle;
}

void
renku_window_destroy(RenkuWindowHandle* handle)
{
	if (handle == nullptr)
		return;
	if (handle->window != nullptr && handle->window->Lock()) {
		handle->window->Quit();
		handle->window = nullptr;
	}
	delete handle;
}

int32_t
renku_window_present_bgra(RenkuWindowHandle* handle, const uint8_t* pixels,
	uint32_t width, uint32_t height, uint32_t row_stride_bytes)
{
	if (handle == nullptr || handle->window == nullptr)
		return -1;
	if (!handle->window->Lock())
		return -1;
	status_t st = handle->window->SurfaceView()->PresentBGRA(pixels, width,
		height, row_stride_bytes);
	handle->window->Unlock();
	return st == B_OK ? 0 : -1;
}

int32_t
renku_window_set_3d_overlay(RenkuWindowHandle* handle, uint32_t scanout_token,
	uint32_t src_width, uint32_t src_height, uint32_t flags, int32_t* out_active)
{
	if (out_active != nullptr)
		*out_active = 0;
	if (handle == nullptr || handle->window == nullptr)
		return -1;

	using TokenFn = int32 (*)(BWindow*);
	using OverlayFn = status_t (*)(int32, uint32, uint32, uint32, uint32,
		float, float, float, float, bool*);

	static TokenFn sTokenFn = reinterpret_cast<TokenFn>(
		dlsym(RTLD_DEFAULT, "_renku_window_client_token"));
	static OverlayFn sOverlayFn = reinterpret_cast<OverlayFn>(
		dlsym(RTLD_DEFAULT, "_renku_set_window_3d_overlay"));

	if (sTokenFn == nullptr || sOverlayFn == nullptr)
		return 0;

	if (!handle->window->Lock())
		return -1;
	int32 winToken = sTokenFn(handle->window);
	BRect bounds = handle->window->SurfaceView()->Bounds();
	handle->window->Unlock();

	if (winToken < 0)
		return -1;

	bool active = false;
	status_t st = sOverlayFn(winToken, scanout_token, src_width, src_height,
		flags, bounds.left, bounds.top, bounds.right, bounds.bottom, &active);
	if (st != B_OK)
		return -1;
	if (out_active != nullptr)
		*out_active = active ? 1 : 0;
	return 0;
}

int32_t
renku_window_poll_event(RenkuWindowHandle* handle, RenkuEvent* out_event)
{
	if (handle == nullptr || out_event == nullptr)
		return 0;
	int32_t got = 0;
	if (handle->eventLock.Lock()) {
		if (!handle->events.empty()) {
			*out_event = handle->events.front();
			handle->events.pop_front();
			got = 1;
		}
		handle->eventLock.Unlock();
	}
	return got;
}

int32_t
renku_window_query_system_font(int32_t kind,
	char* out_family, uint32_t family_cap,
	char* out_style, uint32_t style_cap)
{
	const BFont* font = be_plain_font;
	if (kind == 1)
		font = be_bold_font;
	else if (kind == 2)
		font = be_fixed_font;
	if (font == nullptr)
		return -1;

	font_family fam;
	font_style sty;
	font->GetFamilyAndStyle(&fam, &sty);
	if (out_family != nullptr && family_cap > 0) {
		strlcpy(out_family, fam, family_cap);
	}
	if (out_style != nullptr && style_cap > 0) {
		strlcpy(out_style, sty, style_cap);
	}
	return 0;
}

} // extern "C"

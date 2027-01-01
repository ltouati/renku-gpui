/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 */

#include "renku_window_shim.h"
#include "reveal_policy.h"

#include <Application.h>
#include <Bitmap.h>
#include <Entry.h>
#include <Font.h>
#include <Locker.h>
#include <Menu.h>
#include <Message.h>
#include <OS.h>
#include <Path.h>
#include <Screen.h>
#include <View.h>
#include <Window.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstring>
#include <deque>
#include <dlfcn.h>
#include <memory>
#include <new>
#include <string>


namespace {

static constexpr uint32_t kMaxSurfaceDim = 16384;
static constexpr size_t kMaxEventQueueSize = 256;
static constexpr int32 kMaxDroppedRefsPerMessage = 64;

static BLocker sAppInitLock("renku_gpui_app_init");
static uint32_t sAppRefCount = 0;
static std::atomic<BApplication*> sApp{nullptr};
static thread_id sAppThread = -1;
static sem_id sAppReadySem = -1;
static std::atomic<bool> sAppQuitting{false};
static std::atomic<bool> sAppQuitRequested{false};
static char sAppSignature[128] = "application/x-vnd.RenkuOS-GPUI";
static BLocker sOpenPathsLock("renku_gpui_open_paths");
static std::deque<std::string> sOpenPaths;
static BLocker sWakeupLock("renku_gpui_wakeup");
static RenkuWakeupCallback sWakeupCallback = nullptr;
static void* sWakeupUserData = nullptr;

static void
notify_app_wakeup(void)
{
	if (sWakeupLock.Lock()) {
		RenkuWakeupCallback cb = sWakeupCallback;
		void* ud = sWakeupUserData;
		if (cb != nullptr)
			cb(ud);
		sWakeupLock.Unlock();
	}
}

static void
push_app_open_path(const char* path)
{
	if (path == nullptr || path[0] == '\0')
		return;
	bool pushed = false;
	if (sOpenPathsLock.Lock()) {
		if (sOpenPaths.size() < static_cast<size_t>(kMaxDroppedRefsPerMessage)) {
			sOpenPaths.emplace_back(path);
			pushed = true;
		}
		sOpenPathsLock.Unlock();
	}
	if (pushed)
		notify_app_wakeup();
}

class RenkuApplication : public BApplication {
public:
	explicit RenkuApplication(const char* signature)
		:
		BApplication(signature),
		fSawReadyToRun(false)
	{
	}

	void ReadyToRun() override
	{
		fSawReadyToRun = true;
		BApplication::ReadyToRun();
	}

	void RefsReceived(BMessage* message) override
	{
		if (message == nullptr)
			return;
		entry_ref ref;
		for (int32 i = 0; i < kMaxDroppedRefsPerMessage
			&& message->FindRef("refs", i, &ref) == B_OK; ++i) {
			// Resolve Tracker / BRoster entry_ref without traversing untrusted
			// symlinks on the BApplication looper thread.
			BEntry entry(&ref, false);
			BPath path;
			if (entry.InitCheck() == B_OK && entry.GetPath(&path) == B_OK)
				push_app_open_path(path.Path());
		}
	}

	void ArgvReceived(int32 argc, char** argv) override
	{
		// Skip the initial startup B_ARGV_RECEIVED (already parsed via
		// std::env::args() in main()); forward subsequent invocations routed to
		// an already-running B_SINGLE_LAUNCH instance.
		if (!fSawReadyToRun || argv == nullptr || argc <= 1)
			return;
		for (int32 i = 1; i < argc && i <= kMaxDroppedRefsPerMessage; ++i) {
			if (argv[i] != nullptr && argv[i][0] != '\0' && argv[i][0] != '-')
				push_app_open_path(argv[i]);
		}
	}

	void DispatchMessage(BMessage* message, BHandler* handler) override
	{
		if (message != nullptr && message->what == B_QUIT_REQUESTED
			&& handler == this
			&& !sAppQuitting.load(std::memory_order_acquire)) {
			// Signal the Rust GPUI event loop to tear down ALL windows and GPU
			// resources cleanly before `delete app;` runs in renku_app_shutdown().
			// Intercepting B_QUIT_REQUESTED here (instead of returning false from
			// QuitRequested()) prevents BLooper::_QuitRequested() from replying
			// `result = false` to registrar's ShutdownProcess (`_shutdown_ = true`)
			// or `hey <App> quit`, which otherwise aborts `shutdown` / `shutdown -r`
			// with B_SHUTDOWN_CANCELLED.
			sAppQuitRequested.store(true, std::memory_order_release);
			notify_app_wakeup();
			bool shutdown = false;
			if (message->IsSourceWaiting()
				|| (message->FindBool("_shutdown_", &shutdown) == B_OK && shutdown)) {
				BMessage replyMsg(B_REPLY);
				replyMsg.AddBool("result", true);
				replyMsg.AddInt32("thread", Thread());
				message->SendReply(&replyMsg);
			}
			return;
		}
		BApplication::DispatchMessage(message, handler);
	}

	bool QuitRequested() override
	{
		if (sAppQuitting.load(std::memory_order_acquire))
			return true;
		// Fallback for direct in-process QuitRequested() calls: defer teardown
		// to the Rust GPUI event loop.
		sAppQuitRequested.store(true, std::memory_order_release);
		notify_app_wakeup();
		return false;
	}

private:
	bool fSawReadyToRun;
};

struct RenkuEventQueue {
	std::deque<RenkuEvent> events;
	std::deque<std::string> droppedPaths;
	std::atomic<bool> quitPending{false};
	bool hasPendingResize{false};
	RenkuEvent pendingResize{};
	BLocker lock;

	void PushDroppedPath(const char* path)
	{
		if (path == nullptr || path[0] == '\0')
			return;
		bool pushed = false;
		if (lock.Lock()) {
			if (droppedPaths.size() < 64) {
				droppedPaths.emplace_back(path);
				pushed = true;
			}
			lock.Unlock();
		}
		if (pushed)
			notify_app_wakeup();
	}

	bool PopDroppedPath(char* out, uint32_t cap)
	{
		if (out == nullptr || cap == 0)
			return false;
		bool got = false;
		if (lock.Lock()) {
			while (!droppedPaths.empty()) {
				const std::string& front = droppedPaths.front();
				if (front.size() >= cap) {
					// Never silently truncate a dropped path to a prefix.
					droppedPaths.pop_front();
					continue;
				}
				std::memcpy(out, front.c_str(), front.size() + 1);
				droppedPaths.pop_front();
				got = true;
				break;
			}
			lock.Unlock();
		}
		return got;
	}

	void Push(const RenkuEvent& ev)
	{
		if (ev.kind == RENKU_EVENT_QUIT) {
			quitPending.store(true, std::memory_order_release);
			notify_app_wakeup();
			return;
		}
		bool pushed = false;
		if (lock.Lock()) {
			if (ev.kind == RENKU_EVENT_RESIZED) {
				pendingResize = ev;
				hasPendingResize = true;
				lock.Unlock();
				notify_app_wakeup();
				return;
			}
			if (!events.empty()
				&& (ev.kind == RENKU_EVENT_MOUSE_MOVED
					|| ev.kind == RENKU_EVENT_DISPLAY_BOUNDARY)
				&& events.back().kind == ev.kind) {
				events.back() = ev;
				pushed = true;
			} else {
				if (events.size() >= kMaxEventQueueSize) {
					// Evict an obsolete mouse-move before dropping lifecycle/input events.
					auto it = std::find_if(events.begin(), events.end(),
						[](const RenkuEvent& e) {
							return e.kind == RENKU_EVENT_MOUSE_MOVED;
						});
					if (it != events.end()) {
						events.erase(it);
					} else if (ev.kind == RENKU_EVENT_MOUSE_MOVED) {
						lock.Unlock();
						return;
					} else {
						events.pop_front();
					}
				}
				events.push_back(ev);
				pushed = true;
			}
			lock.Unlock();
		}
		if (pushed)
			notify_app_wakeup();
	}

	bool Pop(RenkuEvent* out)
	{
		if (out == nullptr)
			return false;
		if (quitPending.exchange(false, std::memory_order_acq_rel)) {
			*out = {};
			out->kind = RENKU_EVENT_QUIT;
			return true;
		}
		bool got = false;
		if (lock.Lock()) {
			if (hasPendingResize) {
				*out = pendingResize;
				hasPendingResize = false;
				got = true;
			} else if (!events.empty()) {
				*out = events.front();
				events.pop_front();
				got = true;
			}
			lock.Unlock();
		}
		return got;
	}
};

static int32
app_looper_entry(void* /*arg*/)
{
	BApplication* app = new (std::nothrow) RenkuApplication(sAppSignature);
	if (app == nullptr || app->InitCheck() != B_OK) {
		delete app;
		sApp.store(nullptr, std::memory_order_release);
		release_sem(sAppReadySem);
		return -1;
	}
	sApp.store(app, std::memory_order_release);
	release_sem(sAppReadySem);
	app->Run();
	sApp.store(nullptr, std::memory_order_release);
	delete app;
	return 0;
}

class RenkuSurfaceView : public BView {
public:
	RenkuSurfaceView(BRect frame, bool borderless, bool allowBorderlessDrag,
		bool transparent, bool scaledBacking,
		std::shared_ptr<RenkuEventQueue> queue)
		:
		BView(frame, "renku_gpui_surface", B_FOLLOW_ALL,
			B_WILL_DRAW | B_FRAME_EVENTS),
		fBitmap(nullptr),
		fHasBitmap(false),
		fHasEverPresented(false),
		fQueue(std::move(queue)),
		fBorderless(borderless),
		fAllowBorderlessDrag(allowBorderlessDrag),
		fTransparent(transparent),
		fScaledBacking(scaledBacking),
		fDragMode(0)
	{
		// Keep view background transparent so app_server never pre-fills a
		// bright grey (#D8D8D8) frame before GPUI presents Frame 1 or during
		// the 2D-to-3D hardware underlay promotion transition.
		SetViewColor(B_TRANSPARENT_COLOR);
	}

	~RenkuSurfaceView() override
	{
		delete fBitmap;
	}

	bool HasFallbackBitmap() const
	{
		return fHasBitmap.load(std::memory_order_acquire);
	}

	void MarkUnderlayPresented()
	{
		fHasEverPresented.store(true, std::memory_order_release);
	}

	void ReleaseFallbackBitmap()
	{
		if (fBitmap != nullptr) {
			delete fBitmap;
			fBitmap = nullptr;
			fHasBitmap.store(false, std::memory_order_release);
			// Keep B_TRANSPARENT_COLOR so promoting the 3D underlay never
			// flashes B_PANEL_BACKGROUND_COLOR over the active scanout surface.
			SetViewColor(B_TRANSPARENT_COLOR);
		}
	}

	status_t PresentBGRA(const uint8_t* pixels, uint32_t width,
		uint32_t height, uint32_t rowStride)
	{
		if (pixels == nullptr || width == 0 || height == 0
			|| width > kMaxSurfaceDim || height > kMaxSurfaceDim) {
			return B_BAD_VALUE;
		}
		uint64_t minRowBytes = static_cast<uint64_t>(width) * 4ULL;
		if (static_cast<uint64_t>(rowStride) < minRowBytes)
			return B_BAD_VALUE;

		if (fBitmap == nullptr
			|| static_cast<uint32_t>(fBitmap->Bounds().IntegerWidth() + 1) != width
			|| static_cast<uint32_t>(fBitmap->Bounds().IntegerHeight() + 1) != height) {
			SetViewColor(B_TRANSPARENT_COLOR);
			delete fBitmap;
			fBitmap = new (std::nothrow) BBitmap(
				BRect(0, 0, static_cast<float>(width - 1),
					static_cast<float>(height - 1)),
				fTransparent ? B_RGBA32 : B_RGB32);
			if (fBitmap == nullptr || fBitmap->InitCheck() != B_OK) {
				delete fBitmap;
				fBitmap = nullptr;
				fHasBitmap.store(false, std::memory_order_release);
				return B_NO_MEMORY;
			}
			fHasBitmap.store(true, std::memory_order_release);
		}

		uint8_t* dst = static_cast<uint8_t*>(fBitmap->Bits());
		int32 dstStride = fBitmap->BytesPerRow();
		int32 bitsLen = fBitmap->BitsLength();
		if (dst == nullptr || dstStride <= 0 || bitsLen <= 0)
			return B_NO_MEMORY;
		uint64_t requiredDst = static_cast<uint64_t>(height)
			* static_cast<uint64_t>(dstStride);
		if (static_cast<uint64_t>(bitsLen) < requiredDst)
			return B_BAD_VALUE;

		size_t copyBytes = std::min<size_t>(static_cast<size_t>(minRowBytes),
			static_cast<size_t>(dstStride));
		for (uint32_t y = 0; y < height; ++y) {
			std::memcpy(dst + static_cast<size_t>(y) * static_cast<size_t>(dstStride),
				pixels + static_cast<size_t>(y) * static_cast<size_t>(rowStride),
				copyBytes);
		}

		fHasEverPresented.store(true, std::memory_order_release);
		if (Window() != nullptr && !Window()->IsHidden())
			Invalidate();
		return B_OK;
	}

	// Synchronously blit the prepared fallback BBitmap immediately after Show()
	// on the same BWindow app_server link so WindowBuffer is populated before
	// RedrawDirtyRegion() marks fBufferReady = true (prevents half-black reveals).
	void BlitBitmapNow()
	{
		if (fBitmap == nullptr || Window() == nullptr || Window()->IsHidden())
			return;
		Draw(Bounds());
	}

	void Draw(BRect updateRect) override
	{
		if (fBitmap != nullptr) {
			BRect bmpBounds = fBitmap->Bounds();
			BRect viewBounds = Bounds();
			if (fScaledBacking && bmpBounds != viewBounds) {
				if (fTransparent)
					SetDrawingMode(B_OP_COPY);
				DrawBitmap(fBitmap, bmpBounds, viewBounds);
				return;
			}
			BRect overlap = updateRect & bmpBounds;
			if (overlap.IsValid()) {
				if (fTransparent)
					SetDrawingMode(B_OP_COPY);
				DrawBitmap(fBitmap, overlap, overlap);
			}
			if (renku_win::should_fill_resize_margin(fTransparent, fBorderless)
				&& !bmpBounds.Contains(updateRect)) {
				SetHighUIColor(B_PANEL_BACKGROUND_COLOR);
				if (updateRect.right > bmpBounds.right) {
					FillRect(BRect(
						std::max(updateRect.left, bmpBounds.right + 1.0f),
						updateRect.top, updateRect.right, updateRect.bottom));
				}
				if (updateRect.bottom > bmpBounds.bottom) {
					FillRect(BRect(updateRect.left,
						std::max(updateRect.top, bmpBounds.bottom + 1.0f),
						std::min(updateRect.right, bmpBounds.right),
						updateRect.bottom));
				}
			}
		} else if (renku_win::should_fill_panel_fallback(fTransparent, fBorderless,
				fHasEverPresented.load(std::memory_order_acquire))) {
			SetHighUIColor(B_PANEL_BACKGROUND_COLOR);
			FillRect(updateRect);
		}
	}

	void FrameResized(float newWidth, float newHeight) override
	{
		float cw = std::isfinite(newWidth)
			? std::clamp(newWidth + 1.0f, 1.0f, static_cast<float>(kMaxSurfaceDim))
			: 1.0f;
		float ch = std::isfinite(newHeight)
			? std::clamp(newHeight + 1.0f, 1.0f, static_cast<float>(kMaxSurfaceDim))
			: 1.0f;
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_RESIZED;
		ev.width = static_cast<uint32_t>(cw);
		ev.height = static_cast<uint32_t>(ch);
		_PushEvent(ev);
	}

	void MessageReceived(BMessage* message) override
	{
		if (message->what == B_MOUSE_WHEEL_CHANGED) {
			float dx = 0.0f;
			float dy = 0.0f;
			message->FindFloat("be:wheel_delta_x", &dx);
			float dySafe = 0.0f;
			message->FindFloat("be:wheel_delta_y", &dySafe);
			dy = dySafe;
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_MOUSE_WHEEL;
			ev.x = std::isfinite(dx) ? dx : 0.0f;
			ev.y = std::isfinite(dy) ? dy : 0.0f;
			ev.modifiers = static_cast<uint32_t>(modifiers());
			_PushEvent(ev);
			return;
		}
		if (message->what == B_SIMPLE_DATA || message->what == B_REFS_RECEIVED) {
			entry_ref ref;
			for (int32 i = 0; i < kMaxDroppedRefsPerMessage
				&& message->FindRef("refs", i, &ref) == B_OK; ++i) {
				// Do not traverse untrusted symlinks on the BWindow looper thread.
				BEntry entry(&ref, false);
				BPath path;
				if (entry.InitCheck() == B_OK && entry.GetPath(&path) == B_OK
					&& fQueue != nullptr) {
					fQueue->PushDroppedPath(path.Path());
				}
			}
			return;
		}
		if (message->what == B_COLORS_UPDATED) {
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_COLORS_UPDATED;
			_PushEvent(ev);
		} else if (message->what == B_FONTS_UPDATED) {
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_FONTS_UPDATED;
			_PushEvent(ev);
		} else if (message->what == B_PASTE || message->what == B_COPY
			|| message->what == B_CUT || message->what == B_SELECT_ALL) {
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_KEY_DOWN;
			ev.modifiers = static_cast<uint32_t>(B_COMMAND_KEY);
			ev.utf8[0] = (message->what == B_PASTE) ? 'v'
				: (message->what == B_COPY) ? 'c'
				: (message->what == B_CUT) ? 'x'
				: 'a';
			_PushEvent(ev);
			return;
		}
		BView::MessageReceived(message);
	}

	void MouseMoved(BPoint where, uint32 code, const BMessage* /*drag*/) override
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
		if (code == B_EXITED_VIEW) {
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_MOUSE_EXITED;
			ev.x = where.x;
			ev.y = where.y;
			_PushEvent(ev);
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
		bool avoidFocus = (Window() != nullptr
			&& (Window()->Flags() & B_AVOID_FOCUS) != 0);
		if (!avoidFocus)
			MakeFocus(true);
		int32 buttons = 0;
		int32 clicks = 1;
		int32 mods = 0;
		if (Window() != nullptr && Window()->CurrentMessage() != nullptr) {
			Window()->CurrentMessage()->FindInt32("buttons", &buttons);
			Window()->CurrentMessage()->FindInt32("clicks", &clicks);
			Window()->CurrentMessage()->FindInt32("modifiers", &mods);
		}

		if (fBorderless && fAllowBorderlessDrag
			&& (buttons & B_PRIMARY_MOUSE_BUTTON) != 0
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

		// Capture pointer events until MouseUp so dragging sliders, scrollbars,
		// and selections continues smoothly even if the cursor leaves the view.
		// Never lock window focus on B_AVOID_FOCUS surfaces (Deskbar/popovers)
		// so launching overlays like Mission Control immediately acquires focus.
		if (buttons != 0) {
			uint32 maskOptions = B_NO_POINTER_HISTORY;
			if (!avoidFocus)
				maskOptions |= B_LOCK_WINDOW_FOCUS;
			SetMouseEventMask(B_POINTER_EVENTS, maskOptions);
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
		int32 mods = 0;
		if (Window() != nullptr && Window()->CurrentMessage() != nullptr)
			Window()->CurrentMessage()->FindInt32("modifiers", &mods);
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_MOUSE_UP;
		ev.x = where.x;
		ev.y = where.y;
		ev.modifiers = static_cast<uint32_t>(mods);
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
		if (fQueue != nullptr)
			fQueue->Push(ev);
	}

	BBitmap* fBitmap;
	std::atomic<bool> fHasBitmap;
	std::atomic<bool> fHasEverPresented;
	std::shared_ptr<RenkuEventQueue> fQueue;
	bool fBorderless;
	bool fAllowBorderlessDrag;
	bool fTransparent;
	bool fScaledBacking;
	int fDragMode;
	BPoint fDragStartScreen;
	BRect fDragStartFrame;
};

class RenkuHostWindow;

// Shared lifetime box ensuring RenkuWindowHandle never dereferences a BWindow
// that was destroyed by BApplication::_QuitAllWindows or its own looper.
// Lock order is strictly: BWindow::Lock() (via BMessenger::LockTarget) -> alive->lock.
struct WindowAliveBox {
	BLocker lock{"renku_win_alive"};
	BMessenger messenger;
	RenkuHostWindow* window{nullptr};
};

class RenkuHostWindow : public BWindow {
public:
	RenkuHostWindow(BRect frame, const char* title, window_look look,
		window_feel feel, uint32 winFlags, uint32 workspaces,
		bool borderless, bool allowBorderlessDrag, bool transparent,
		bool scaledBacking, bool avoidFocus, bool matchScreen,
		std::shared_ptr<RenkuEventQueue> queue,
		std::shared_ptr<WindowAliveBox> alive)
		:
		BWindow(frame, title, look, feel, winFlags, workspaces),
		fQueue(std::move(queue)),
		fAlive(std::move(alive)),
		fScreenFrame(0, 0, -1, -1),
		fWasFullyOnScreen(true),
		fFullscreen(false),
		fMatchScreen(matchScreen),
		fHasBeenShown(false),
		fAvoidFocus(avoidFocus),
		fSavedFrame(frame),
		fSavedLook(look)
	{
		if (fAlive != nullptr && fAlive->lock.Lock()) {
			fAlive->window = this;
			fAlive->messenger = BMessenger(this);
			fAlive->lock.Unlock();
		}
		BScreen screen(this);
		if (screen.IsValid()) {
			fScreenFrame = screen.Frame();
			fWasFullyOnScreen = fScreenFrame.Contains(frame);
		}
		fView = new (std::nothrow) RenkuSurfaceView(Bounds(), borderless,
			allowBorderlessDrag, transparent, scaledBacking, fQueue);
		if (fView != nullptr) {
			AddChild(fView);
			// Clear BWindow's default pure-white fTopView background so Show()
			// or resize can never flash white pixels before GPUI presents.
			if (BView* topView = fView->Parent())
				topView->SetViewColor(B_TRANSPARENT_COLOR);
			if (!fAvoidFocus)
				fView->MakeFocus(true);
		}
	}

	~RenkuHostWindow() override
	{
		if (fAlive != nullptr && fAlive->lock.Lock()) {
			if (fAlive->window == this)
				fAlive->window = nullptr;
			fAlive->lock.Unlock();
		}
	}

	RenkuSurfaceView* SurfaceView() const { return fView; }
	bool IsFullscreen() const { return fFullscreen; }
	bool HasBeenShown() const
	{
		return fHasBeenShown.load(std::memory_order_acquire);
	}

	// Reveal the window atomically after Frame 1 has been rendered so users
	// never see an uninitialized white/grey WindowBuffer flash before GPUI draws.
	// Caller must hold this BWindow's lock; Run() must already have started.
	void EnsureShown()
	{
		if (fHasBeenShown.load(std::memory_order_acquire))
			return;
		const bool hasFallback = (fView != nullptr && fView->HasFallbackBitmap());
		const BRect origFrame = Frame();
		const bool startsOffscreen = fScreenFrame.IsValid() && !fScreenFrame.Contains(origFrame);
		float offX = 0.0f;
		if (!startsOffscreen
			&& renku_win::should_offscreen_preblit_on_reveal(false, hasFallback,
				fScreenFrame.IsValid(), fScreenFrame.right, &offX)) {
			MoveTo(offX, origFrame.top);
			Show();
			if (!IsHidden() && fView != nullptr && fView->HasFallbackBitmap()) {
				fView->BlitBitmapNow();
				Sync();
			}
			MoveTo(origFrame.left, origFrame.top);
			Sync();
		} else {
			Show();
			if (!IsHidden() && hasFallback) {
				fView->BlitBitmapNow();
				Sync();
			}
		}
		fHasBeenShown.store(true, std::memory_order_release);
		if (fScreenFrame.IsValid())
			fWasFullyOnScreen = fScreenFrame.Contains(Frame());
		if (!fAvoidFocus) {
			Activate(true);
			if (fView != nullptr)
				fView->MakeFocus(true);
		}
	}

	void SetVisible(bool visible)
	{
		if (visible) {
			if (!fHasBeenShown.load(std::memory_order_acquire)) {
				EnsureShown();
			} else {
				bool wasHidden = IsHidden();
				while (IsHidden())
					Show();
				if (wasHidden) {
					if (fView != nullptr && fView->HasFallbackBitmap())
						fView->BlitBitmapNow();
					Sync();
				}
				if (!fAvoidFocus) {
					Activate(true);
					if (fView != nullptr)
						fView->MakeFocus(true);
				}
			}
		} else {
			if (fHasBeenShown.load(std::memory_order_acquire) && !IsHidden()) {
				Hide();
				Sync();
			}
		}
	}

	void SetFullscreen(bool enable)
	{
		if (enable == fFullscreen)
			return;
		if (enable) {
			BScreen screen(this);
			BRect sf = screen.IsValid() ? screen.Frame() : fScreenFrame;
			if (!sf.IsValid() || sf.Width() <= 0 || sf.Height() <= 0)
				return;
			fSavedFrame = Frame();
			fSavedLook = Look();
			fFullscreen = true;
			SetLook(B_NO_BORDER_WINDOW_LOOK);
			MoveTo(sf.left, sf.top);
			ResizeTo(sf.Width(), sf.Height());
			if (HasBeenShown())
				Activate(true);
		} else {
			fFullscreen = false;
			SetLook(fSavedLook);
			MoveTo(fSavedFrame.left, fSavedFrame.top);
			ResizeTo(fSavedFrame.Width(), fSavedFrame.Height());
			if (HasBeenShown())
				Activate(true);
		}
		if (fView != nullptr)
			fView->MakeFocus(true);
	}

	void ScreenChanged(BRect screenSize, color_space depth) override
	{
		BWindow::ScreenChanged(screenSize, depth);
		fScreenFrame = screenSize;
		if ((fFullscreen || fMatchScreen) && screenSize.IsValid()
			&& screenSize.Width() > 0 && screenSize.Height() > 0) {
			if (Frame() != screenSize) {
				MoveTo(screenSize.left, screenSize.top);
				ResizeTo(screenSize.Width(), screenSize.Height());
			}
		}
		_CheckScreenBoundary();
	}

	void FrameMoved(BPoint newPosition) override
	{
		BWindow::FrameMoved(newPosition);
		_CheckScreenBoundary();
	}

	void FrameResized(float newWidth, float newHeight) override
	{
		BWindow::FrameResized(newWidth, newHeight);
		if (fScreenFrame.IsValid())
			fWasFullyOnScreen = fScreenFrame.Contains(Frame());
	}

	void WindowActivated(bool active) override
	{
		BWindow::WindowActivated(active);
		if (active && fView != nullptr)
			fView->MakeFocus(true);
		if (fQueue != nullptr) {
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_ACTIVATED;
			ev.buttons = active ? 1U : 0U;
			fQueue->Push(ev);
		}
	}

	void DispatchMessage(BMessage* message, BHandler* handler) override
	{
		if (message != nullptr && message->what == B_KEY_DOWN) {
			int32 key = 0;
			const char* bytes = nullptr;
			message->FindInt32("key", &key);
			message->FindString("bytes", &bytes);
			if ((key == 0x01 || (bytes != nullptr && bytes[0] == B_ESCAPE))
				&& fFullscreen) {
				SetFullscreen(false);
				return;
			}
		}
		BWindow::DispatchMessage(message, handler);
	}

	bool QuitRequested() override
	{
		RenkuEvent ev = {};
		ev.kind = RENKU_EVENT_QUIT;
		if (fQueue != nullptr)
			fQueue->Push(ev);
		if (sAppQuitting.load(std::memory_order_acquire))
			return true;
		return false;
	}

private:
	void _CheckScreenBoundary()
	{
		if (!renku_win::should_check_screen_boundary(
				fHasBeenShown.load(std::memory_order_acquire),
				fScreenFrame.IsValid())) {
			return;
		}
		bool nowOnScreen = fScreenFrame.Contains(Frame());
		if (nowOnScreen != fWasFullyOnScreen) {
			fWasFullyOnScreen = nowOnScreen;
			RenkuEvent ev = {};
			ev.kind = RENKU_EVENT_DISPLAY_BOUNDARY;
			if (fQueue != nullptr)
				fQueue->Push(ev);
		}
	}

	RenkuSurfaceView* fView;
	std::shared_ptr<RenkuEventQueue> fQueue;
	std::shared_ptr<WindowAliveBox> fAlive;
	BRect fScreenFrame;
	bool fWasFullyOnScreen;
	bool fFullscreen;
	bool fMatchScreen;
	std::atomic<bool> fHasBeenShown;
	bool fAvoidFocus;
	BRect fSavedFrame;
	window_look fSavedLook;
};

} // namespace

struct RenkuWindowHandle {
	std::shared_ptr<WindowAliveBox>  alive;
	std::shared_ptr<RenkuEventQueue> queue;
};

namespace {

class LockedWindow {
public:
	explicit LockedWindow(RenkuWindowHandle* handle)
		:
		fWin(nullptr)
	{
		if (handle == nullptr || handle->alive == nullptr)
			return;
		BMessenger msg;
		RenkuHostWindow* candidate = nullptr;
		if (handle->alive->lock.Lock()) {
			candidate = handle->alive->window;
			msg = handle->alive->messenger;
			handle->alive->lock.Unlock();
		}
		if (candidate == nullptr || !msg.IsValid())
			return;
		if (!msg.LockTarget())
			return;
		// Re-verify pointer under BWindow::Lock() -> alive->lock order.
		bool stillAlive = false;
		if (handle->alive->lock.Lock()) {
			stillAlive = (handle->alive->window == candidate);
			handle->alive->lock.Unlock();
		}
		if (!stillAlive) {
			// Target looper was somehow replaced; unlock defensively via msg target.
			BLooper* looper = nullptr;
			msg.Target(&looper);
			if (looper != nullptr)
				looper->Unlock();
			return;
		}
		fWin = candidate;
	}

	~LockedWindow()
	{
		if (fWin != nullptr)
			fWin->Unlock();
	}

	LockedWindow(const LockedWindow&) = delete;
	LockedWindow& operator=(const LockedWindow&) = delete;

	RenkuHostWindow* Get() const { return fWin; }
	explicit operator bool() const { return fWin != nullptr; }

	void QuitAndRelease()
	{
		if (fWin != nullptr) {
			RenkuHostWindow* w = fWin;
			fWin = nullptr;
			w->Quit();
		}
	}

private:
	RenkuHostWindow* fWin;
};

} // namespace

extern "C" {

int32_t
renku_app_init(const char* signature)
{
	if (!sAppInitLock.Lock())
		return -1;

	if (sApp.load(std::memory_order_acquire) != nullptr) {
		sAppRefCount++;
		sAppInitLock.Unlock();
		return 0;
	}
	if (signature != nullptr && signature[0] != '\0') {
		strlcpy(sAppSignature, signature, sizeof(sAppSignature));
	}
	sAppQuitRequested.store(false, std::memory_order_release);
	sAppReadySem = create_sem(0, "renku_gpui_app_ready");
	if (sAppReadySem < B_OK) {
		sAppInitLock.Unlock();
		return -1;
	}
	sAppThread = spawn_thread(app_looper_entry, "renku_gpui_app",
		B_NORMAL_PRIORITY, nullptr);
	if (sAppThread < B_OK) {
		delete_sem(sAppReadySem);
		sAppReadySem = -1;
		sAppInitLock.Unlock();
		return -1;
	}
	if (resume_thread(sAppThread) != B_OK) {
		kill_thread(sAppThread);
		sAppThread = -1;
		delete_sem(sAppReadySem);
		sAppReadySem = -1;
		sAppInitLock.Unlock();
		return -1;
	}
	while (acquire_sem(sAppReadySem) == B_INTERRUPTED) {}
	delete_sem(sAppReadySem);
	sAppReadySem = -1;
	int32_t rc = (sApp.load(std::memory_order_acquire) != nullptr) ? 0 : -1;
	if (rc == 0) {
		sAppRefCount = 1;
	} else if (sAppThread >= 0) {
		status_t exitCode = 0;
		while (wait_for_thread(sAppThread, &exitCode) == B_INTERRUPTED) {}
		sAppThread = -1;
	}
	sAppInitLock.Unlock();
	return rc;
}

int32_t
renku_app_try_retain(void)
{
	if (!sAppInitLock.Lock())
		return 0;
	int32_t ok = 0;
	if (sApp.load(std::memory_order_acquire) != nullptr
		&& sAppRefCount > 0
		&& !sAppQuitting.load(std::memory_order_acquire)) {
		sAppRefCount++;
		ok = 1;
	}
	sAppInitLock.Unlock();
	return ok;
}

void
renku_app_release(void)
{
	renku_app_shutdown();
}

int32_t
renku_app_quit_requested(void)
{
	return sAppQuitRequested.exchange(false, std::memory_order_acq_rel) ? 1 : 0;
}

int32_t
renku_app_poll_open_path(char* out_path, uint32_t out_cap)
{
	if (out_path == nullptr || out_cap == 0)
		return 0;
	int32_t got = 0;
	if (sOpenPathsLock.Lock()) {
		while (!sOpenPaths.empty()) {
			const std::string& front = sOpenPaths.front();
			if (front.size() >= out_cap) {
				// Never silently truncate a received path to a prefix.
				sOpenPaths.pop_front();
				continue;
			}
			std::memcpy(out_path, front.data(), front.size());
			out_path[front.size()] = '\0';
			sOpenPaths.pop_front();
			got = 1;
			break;
		}
		sOpenPathsLock.Unlock();
	}
	return got;
}

void
renku_app_set_wakeup_callback(RenkuWakeupCallback callback, void* user_data)
{
	if (sWakeupLock.Lock()) {
		sWakeupCallback = callback;
		sWakeupUserData = user_data;
		sWakeupLock.Unlock();
	}
}

void
renku_app_shutdown(void)
{
	if (!sAppInitLock.Lock())
		return;
	if (sAppRefCount > 1) {
		sAppRefCount--;
		sAppInitLock.Unlock();
		return;
	}
	sAppRefCount = 0;
	renku_app_set_wakeup_callback(nullptr, nullptr);
	if (sOpenPathsLock.Lock()) {
		sOpenPaths.clear();
		sOpenPathsLock.Unlock();
	}
	if (sAppThread < 0) {
		sAppQuitRequested.store(false, std::memory_order_release);
		sAppInitLock.Unlock();
		return;
	}
	sAppQuitting.store(true, std::memory_order_release);
	// Use kernel-port-backed be_app_messenger instead of dereferencing sApp
	// directly so shutdown cannot race app_looper_entry's `delete app;`.
	if (be_app_messenger.IsValid()) {
		BMessage quit(B_QUIT_REQUESTED);
		be_app_messenger.SendMessage(&quit, static_cast<BHandler*>(nullptr), 250000);
	}
	status_t exitCode = 0;
	while (wait_for_thread(sAppThread, &exitCode) == B_INTERRUPTED) {}
	sAppThread = -1;
	sAppQuitting.store(false, std::memory_order_release);
	sAppQuitRequested.store(false, std::memory_order_release);
	sAppInitLock.Unlock();
}

static inline void
clamp_to_slide_envelope(const BRect& sf, float w, float h, float* x, float* y)
{
	float min_x = sf.left - w;
	float max_x = sf.right + 1.0f;
	float min_y = sf.top - h;
	float max_y = sf.bottom + 1.0f;
	*x = std::max(min_x, std::min(*x, max_x));
	*y = std::max(min_y, std::min(*y, max_y));
}

static RenkuWindowHandle*
create_window_impl(const char* title, bool has_pos, float pos_x, float pos_y,
	uint32_t width, uint32_t height, uint32_t flags)
{
	if (sApp.load(std::memory_order_acquire) == nullptr
		|| width == 0 || height == 0 || width > kMaxSurfaceDim
		|| height > kMaxSurfaceDim
		|| (has_pos && (!std::isfinite(pos_x) || !std::isfinite(pos_y)))) {
		return nullptr;
	}

	auto queue = std::make_shared<RenkuEventQueue>();
	auto alive = std::make_shared<WindowAliveBox>();
	RenkuWindowHandle* handle = new (std::nothrow) RenkuWindowHandle();
	if (handle == nullptr)
		return nullptr;
	handle->queue = queue;
	handle->alive = alive;

	bool borderless = (flags & RENKU_WINDOW_FLAG_BORDERLESS) != 0;
	bool hasShadow = (flags & RENKU_WINDOW_FLAG_SHADOW) != 0;
	bool transparent = (flags & RENKU_WINDOW_FLAG_TRANSPARENT) != 0;
	bool scaledBacking = (flags & RENKU_WINDOW_FLAG_SCALED_BACKING) != 0;
	window_look look = transparent
		? B_NO_BORDER_WINDOW_LOOK
		: (borderless
			? (hasShadow ? B_BORDERED_WINDOW_LOOK : B_NO_BORDER_WINDOW_LOOK)
			: B_TITLED_WINDOW_LOOK);
	window_feel feel = (flags & RENKU_WINDOW_FLAG_FLOATING)
		? B_FLOATING_ALL_WINDOW_FEEL
		: B_NORMAL_WINDOW_FEEL;
	bool isDeskbar = (flags & RENKU_WINDOW_FLAG_DESKBAR) != 0;
	bool allWorkspaces = isDeskbar
		|| (flags & RENKU_WINDOW_FLAG_ALL_WORKSPACES) != 0;
	bool avoidFocus = (flags & RENKU_WINDOW_FLAG_AVOID_FOCUS) != 0;
	bool matchScreen = (flags & RENKU_WINDOW_FLAG_MATCH_SCREEN) != 0;
	uint32 winFlags = B_ASYNCHRONOUS_CONTROLS;
	if (transparent) {
#ifdef B_TRANSPARENT_WINDOW
		winFlags |= B_TRANSPARENT_WINDOW;
#else
		winFlags |= 0x80000000u;
#endif
	}
	if (isDeskbar) {
		winFlags |= B_WILL_ACCEPT_FIRST_CLICK | B_NOT_ZOOMABLE
			| B_NOT_CLOSABLE | B_NOT_MINIMIZABLE | B_NOT_MOVABLE
			| B_NOT_RESIZABLE;
	}
	if (avoidFocus)
		winFlags |= B_AVOID_FOCUS | B_WILL_ACCEPT_FIRST_CLICK;
	uint32 workspaces = allWorkspaces ? B_ALL_WORKSPACES : B_CURRENT_WORKSPACE;
	bool allowBorderlessDrag = !isDeskbar && !allWorkspaces && !avoidFocus && !matchScreen;

	float left = 120.0f;
	float top = 100.0f;
	BScreen screen(B_MAIN_SCREEN_ID);
	if (has_pos) {
		left = pos_x;
		top = pos_y;
		if (screen.IsValid()) {
			BRect sf = screen.Frame();
			if ((flags & RENKU_WINDOW_FLAG_ALLOW_OFFSCREEN) != 0) {
				clamp_to_slide_envelope(sf, static_cast<float>(width),
					static_cast<float>(height), &left, &top);
			} else {
				float max_left = std::max(sf.left, sf.right - static_cast<float>(width) + 1.0f);
				float max_top = std::max(sf.top, sf.bottom - static_cast<float>(height) + 1.0f);
				left = std::max(sf.left, std::min(left, max_left));
				top = std::max(sf.top, std::min(top, max_top));
			}
		}
	} else if ((flags & RENKU_WINDOW_FLAG_BORDERLESS) != 0) {
		if (screen.IsValid()) {
			BRect sf = screen.Frame();
			float sw = sf.Width() + 1.0f;
			float sh = sf.Height() + 1.0f;
			left = std::max(0.0f, sf.left + (sw - static_cast<float>(width)) * 0.5f);
			top = std::max(0.0f, sf.top + sh * 0.21f);
		}
	} else if (screen.IsValid()) {
		BRect sf = screen.Frame();
		float sw = sf.Width() + 1.0f;
		float sh = sf.Height() + 1.0f;
		float max_left = std::max(sf.left + 8.0f, sf.right - static_cast<float>(width) - 8.0f);
		float max_top = std::max(sf.top + 28.0f, sf.bottom - static_cast<float>(height) - 52.0f);
		if (left > max_left)
			left = std::max(sf.left + 8.0f, sf.left + (sw - static_cast<float>(width)) * 0.5f);
		if (top > max_top)
			top = std::max(sf.top + 28.0f, sf.top + (sh - static_cast<float>(height) - 44.0f) * 0.5f);
	}

	BRect frame(left, top, left + static_cast<float>(width) - 1.0f,
		top + static_cast<float>(height) - 1.0f);
	RenkuHostWindow* win = new (std::nothrow) RenkuHostWindow(frame,
		title != nullptr ? title : "RenkuOS GPUI", look, feel, winFlags,
		workspaces, borderless, allowBorderlessDrag, transparent,
		scaledBacking, avoidFocus, matchScreen, queue, alive);
	if (win == nullptr || win->SurfaceView() == nullptr) {
		if (win != nullptr && win->Lock())
			win->Quit();
		delete handle;
		return nullptr;
	}
	// Start the window looper while keeping the window hidden until Frame 1
	// is presented via PresentBGRA / Set3DOverlay (eliminates activation flash).
	win->Run();
	return handle;
}

RenkuWindowHandle*
renku_window_create(const char* title, uint32_t width, uint32_t height,
	uint32_t flags)
{
	return create_window_impl(title, false, 0.0f, 0.0f, width, height, flags);
}

RenkuWindowHandle*
renku_window_create_at(const char* title, float x, float y, uint32_t width,
	uint32_t height, uint32_t flags)
{
	return create_window_impl(title, true, x, y, width, height, flags);
}

void
renku_window_set_position(RenkuWindowHandle* handle, float x, float y)
{
	if (!std::isfinite(x) || !std::isfinite(y))
		return;
	LockedWindow lw(handle);
	if (!lw)
		return;
	BRect frame = lw.Get()->Frame();
	float w = frame.Width() + 1.0f;
	float h = frame.Height() + 1.0f;
	BScreen screen(B_MAIN_SCREEN_ID);
	if (screen.IsValid()) {
		BRect sf = screen.Frame();
		float max_x = std::max(sf.left, sf.right - w + 1.0f);
		float max_y = std::max(sf.top, sf.bottom - h + 1.0f);
		x = std::max(sf.left, std::min(x, max_x));
		y = std::max(sf.top, std::min(y, max_y));
	}
	lw.Get()->MoveTo(x, y);
}

void
renku_window_set_slide_position(RenkuWindowHandle* handle, float x, float y)
{
	if (!std::isfinite(x) || !std::isfinite(y))
		return;
	LockedWindow lw(handle);
	if (!lw)
		return;
	BRect frame = lw.Get()->Frame();
	float w = frame.Width() + 1.0f;
	float h = frame.Height() + 1.0f;
	BScreen screen(B_MAIN_SCREEN_ID);
	if (screen.IsValid()) {
		BRect sf = screen.Frame();
		clamp_to_slide_envelope(sf, w, h, &x, &y);
	}
	lw.Get()->MoveTo(x, y);
	lw.Get()->Sync();
}

void
renku_window_set_frame(RenkuWindowHandle* handle, float x, float y,
	uint32_t width, uint32_t height)
{
	if (!std::isfinite(x) || !std::isfinite(y)
		|| width == 0 || height == 0
		|| width > kMaxSurfaceDim || height > kMaxSurfaceDim) {
		return;
	}
	LockedWindow lw(handle);
	if (!lw)
		return;
	BScreen screen(B_MAIN_SCREEN_ID);
	if (screen.IsValid()) {
		BRect sf = screen.Frame();
		float max_x = std::max(sf.left, sf.right - static_cast<float>(width) + 1.0f);
		float max_y = std::max(sf.top, sf.bottom - static_cast<float>(height) + 1.0f);
		x = std::max(sf.left, std::min(x, max_x));
		y = std::max(sf.top, std::min(y, max_y));
	}
	BRect desired(x, y, x + static_cast<float>(width) - 1.0f,
		y + static_cast<float>(height) - 1.0f);
	if (lw.Get()->Frame() != desired) {
		lw.Get()->MoveTo(x, y);
		lw.Get()->ResizeTo(static_cast<float>(width) - 1.0f,
			static_cast<float>(height) - 1.0f);
	}
}

void
renku_window_set_visible(RenkuWindowHandle* handle, int32_t visible)
{
	LockedWindow lw(handle);
	if (!lw)
		return;
	lw.Get()->SetVisible(visible != 0);
}

void
renku_window_set_always_on_top(RenkuWindowHandle* handle, int32_t on_top)
{
	LockedWindow lw(handle);
	if (!lw)
		return;
	lw.Get()->SetFeel(on_top != 0
		? B_FLOATING_ALL_WINDOW_FEEL
		: B_NORMAL_WINDOW_FEEL);
}

int32_t
renku_window_poll_dropped_path(RenkuWindowHandle* handle,
	char* out_path, uint32_t out_cap)
{
	if (handle == nullptr || handle->queue == nullptr)
		return 0;
	return handle->queue->PopDroppedPath(out_path, out_cap) ? 1 : 0;
}

void
renku_window_destroy(RenkuWindowHandle* handle)
{
	if (handle == nullptr)
		return;
	{
		LockedWindow lw(handle);
		if (lw)
			lw.QuitAndRelease();
	}
	delete handle;
}

void
renku_window_set_title(RenkuWindowHandle* handle, const char* title)
{
	if (title == nullptr)
		return;
	LockedWindow lw(handle);
	if (!lw)
		return;
	lw.Get()->SetTitle(title);
}

int32_t
renku_window_set_fullscreen(RenkuWindowHandle* handle, int32_t fullscreen)
{
	LockedWindow lw(handle);
	if (!lw)
		return -1;
	lw.Get()->SetFullscreen(fullscreen != 0);
	return lw.Get()->IsFullscreen() ? 1 : 0;
}

int32_t
renku_window_is_fullscreen(RenkuWindowHandle* handle)
{
	LockedWindow lw(handle);
	if (!lw)
		return 0;
	return lw.Get()->IsFullscreen() ? 1 : 0;
}

int32_t
renku_window_present_bgra(RenkuWindowHandle* handle, const uint8_t* pixels,
	uint32_t width, uint32_t height, uint32_t row_stride_bytes)
{
	LockedWindow lw(handle);
	if (!lw)
		return -1;
	RenkuSurfaceView* view = lw.Get()->SurfaceView();
	status_t st = (view != nullptr)
		? view->PresentBGRA(pixels, width, height, row_stride_bytes)
		: B_ERROR;
	if (st == B_OK)
		lw.Get()->EnsureShown();
	return st == B_OK ? 0 : -1;
}

int32_t
renku_window_set_3d_overlay(RenkuWindowHandle* handle, uint32_t scanout_token,
	uint32_t src_width, uint32_t src_height, uint32_t flags, int32_t* out_active)
{
	if (out_active != nullptr)
		*out_active = 0;

	using TokenFn = int32 (*)(BWindow*);
	using OverlayFn = status_t (*)(int32, uint32, uint32, uint32, uint32,
		float, float, float, float, bool*);

	static const TokenFn sTokenFn = reinterpret_cast<TokenFn>(
		dlsym(RTLD_DEFAULT, "_renku_get_window_token"));
	static const OverlayFn sOverlayFn = reinterpret_cast<OverlayFn>(
		dlsym(RTLD_DEFAULT, "_renku_set_window_3d_overlay"));

	if (sTokenFn == nullptr || sOverlayFn == nullptr)
		return 0;

	int32 winToken = -1;
	{
		LockedWindow lw(handle);
		if (!lw)
			return -1;
		winToken = sTokenFn(lw.Get());
	}

	if (winToken < 0)
		return -1;

	// Pass an invalid viewFrame (0, 0, -1, -1) so app_server binds the 3D
	// underlay to the entire live CompositeContentRegion() across resizes
	// instead of clamping to a stale pre-resize BView::Bounds() rect.
	bool active = false;
	status_t st = sOverlayFn(winToken, scanout_token, src_width, src_height,
		flags, 0.0f, 0.0f, -1.0f, -1.0f, &active);
	if (st != B_OK)
		return -1;
	if (active) {
		LockedWindow lw(handle);
		if (lw) {
			RenkuSurfaceView* view = lw.Get()->SurfaceView();
			if (view != nullptr) {
				view->MarkUnderlayPresented();
				if (view->HasFallbackBitmap())
					view->ReleaseFallbackBitmap();
			}
			if (!lw.Get()->HasBeenShown())
				lw.Get()->EnsureShown();
		}
	}
	if (out_active != nullptr)
		*out_active = active ? 1 : 0;
	return 0;
}

int32_t
renku_window_poll_event(RenkuWindowHandle* handle, RenkuEvent* out_event)
{
	if (handle == nullptr || handle->queue == nullptr || out_event == nullptr)
		return 0;
	return handle->queue->Pop(out_event) ? 1 : 0;
}

int32_t
renku_window_query_mouse_screen(RenkuWindowHandle* handle,
	float* out_x, float* out_y, uint32_t* out_buttons)
{
	LockedWindow lw(handle);
	if (!lw)
		return -2;
	RenkuSurfaceView* view = lw.Get()->SurfaceView();
	if (view == nullptr)
		return -3;
	BPoint where(0.0f, 0.0f);
	uint32 buttons = 0;
	view->GetMouse(&where, &buttons, false);
	BPoint screenPt = view->ConvertToScreen(where);
	if (out_x != nullptr)
		*out_x = screenPt.x;
	if (out_y != nullptr)
		*out_y = screenPt.y;
	if (out_buttons != nullptr)
		*out_buttons = static_cast<uint32_t>(buttons);
	return 0;
}

int32_t
renku_window_query_system_font(int32_t kind,
	char* out_family, uint32_t family_cap,
	char* out_style, uint32_t style_cap)
{
	if (be_app == nullptr)
		return -1;

	if (kind == 3) {
		menu_info mInfo = {};
		if (get_menu_info(&mInfo) == B_OK && mInfo.f_family[0] != '\0') {
			if (out_family != nullptr && family_cap > 0)
				strlcpy(out_family, mInfo.f_family, family_cap);
			if (out_style != nullptr && style_cap > 0)
				strlcpy(out_style, mInfo.f_style, style_cap);
			return 0;
		}
	}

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

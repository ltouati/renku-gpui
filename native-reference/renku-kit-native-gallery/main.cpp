// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT
//
// Native Haiku / BeOS Interface Kit reference gallery mirroring
// `crates/renku-kit-gallery` widget-for-widget for pixel-perfect visual
// comparison against `renku-kit` (GPUI).

#include <Alert.h>
#include <Application.h>
#include <Box.h>
#include <Button.h>
#include <CheckBox.h>
#include <GroupLayout.h>
#include <LayoutBuilder.h>
#include <ListItem.h>
#include <ListView.h>
#include <MenuField.h>
#include <MenuItem.h>
#include <OutlineListView.h>
#include <PopUpMenu.h>
#include <RadioButton.h>
#include <Screen.h>
#include <ScrollView.h>
#include <SeparatorView.h>
#include <Slider.h>
#include <StatusBar.h>
#include <String.h>
#include <StringView.h>
#include <TabView.h>
#include <TextControl.h>
#include <Window.h>

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum {
	MSG_SHOW_ALERT_TIMER = 'alrt',
	MSG_OPEN_MENU_TIMER = 'menu',
	MSG_BTN_INFO = 'info',
	MSG_BTN_IDEA = 'idea',
	MSG_BTN_WARN = 'warn',
	MSG_BTN_STOP = 'stop',
};

static BRect
ComputeGalleryFrame(bool borderless)
{
	const float w = 900.0f;
	const float h = 580.0f;
	if (!borderless)
		return BRect(100, 60, 100 + w - 1, 60 + h - 1);
	BScreen screen(B_MAIN_SCREEN_ID);
	BRect sf = screen.Frame();
	float left = floorf((sf.Width() - w) * 0.5f);
	float top = floorf((sf.Height() - h) * 0.21f);
	return BRect(left, top, left + w - 1, top + h - 1);
}

class NativeGalleryWindow : public BWindow {
public:
	NativeGalleryWindow(int initialTab, bool showAlert, bool borderless, bool noText)
		: BWindow(ComputeGalleryFrame(borderless),
			"RenkuOS Interface Kit Gallery (Native C++)",
			borderless ? B_NO_BORDER_WINDOW_LOOK : B_TITLED_WINDOW_LOOK,
			B_NORMAL_WINDOW_FEEL, B_QUIT_ON_WINDOW_CLOSE),
		  fTabView(NULL),
		  fShowAlert(showAlert),
		  fNoText(noText)
	{
		auto T = [noText](const char* s) -> const char* { return noText ? "" : s; };
		auto setBtnMin = [noText](BButton* b) {
			if (noText)
				b->SetExplicitSize(BSize(111, 44));
		};

		fTabView = new BTabView("tabs", B_WIDTH_FROM_LABEL);
		fTabView->SetBorder(B_FANCY_BORDER);

		// ---- Tab 0: Controls & Input ----
		BView* tab0 = new BView(noText ? "                       " : "Controls & Input", B_WILL_DRAW);
		tab0->SetViewUIColor(B_PANEL_BACKGROUND_COLOR);

		BTextControl* textCtrl = new BTextControl("input", NULL, T("Hello from RenkuOS!"), NULL);
		BButton* clearBtn = new BButton("clear", T("Clear"), NULL);
		setBtnMin(clearBtn);

		BButton* primaryBtn = new BButton("primary", T("Primary (0)"), NULL);
		setBtnMin(primaryBtn);
		primaryBtn->MakeDefault(true);
		BButton* stdBtn = new BButton("std", T("Standard"), NULL);
		setBtnMin(stdBtn);
		BButton* compactBtn = new BButton("compact", T("Compact"), NULL);
		setBtnMin(compactBtn);

		BBox* checkBoxGroup = new BBox("checkbox_group");
		if (!noText)
			checkBoxGroup->SetLabel("BCheckBox");
		BCheckBox* cb1 = new BCheckBox("cb1", T("Subpixel antialiasing"), NULL);
		cb1->SetValue(B_CONTROL_ON);
		BCheckBox* cb2 = new BCheckBox("cb2", T("Live BFS query indexing"), NULL);
		BLayoutBuilder::Group<>(checkBoxGroup, B_VERTICAL, B_USE_HALF_ITEM_SPACING)
			.SetInsets(B_USE_DEFAULT_SPACING, B_USE_BIG_INSETS, B_USE_DEFAULT_SPACING,
				B_USE_DEFAULT_SPACING)
			.Add(cb1)
			.Add(cb2)
			.AddGlue();

		BBox* radioGroup = new BBox("radio_group");
		if (!noText)
			radioGroup->SetLabel("BRadioButton");
		BRadioButton* r0 = new BRadioButton("r0", T("Haiku Light"), NULL);
		BRadioButton* r1 = new BRadioButton("r1", T("Renku Default"), NULL);
		r1->SetValue(B_CONTROL_ON);
		BRadioButton* r2 = new BRadioButton("r2", T("Dark Slate"), NULL);
		BLayoutBuilder::Group<>(radioGroup, B_VERTICAL, B_USE_HALF_ITEM_SPACING)
			.SetInsets(B_USE_DEFAULT_SPACING, B_USE_BIG_INSETS, B_USE_DEFAULT_SPACING,
				B_USE_DEFAULT_SPACING)
			.Add(r0)
			.Add(r1)
			.Add(r2)
			.AddGlue();

		BSlider* slider = new BSlider("slider", noText ? NULL : "BSlider: 65%", NULL, 0, 100, B_HORIZONTAL);
		slider->SetValue(65);
		slider->SetHashMarks(B_HASH_MARKS_BOTTOM);
		slider->SetHashMarkCount(11);
		slider->UseFillColor(true);

		BStatusBar* statusBar = new BStatusBar("status", T("Installing renku_spotlight.hpkg..."), T("68%"));
		statusBar->SetMaxValue(100.0f);
		statusBar->SetTo(68.0f);

		BButton* barDec = new BButton("bar_dec", T("-15%"), NULL);
		setBtnMin(barDec);
		BButton* barInc = new BButton("bar_inc", T("+15%"), NULL);
		setBtnMin(barInc);

		BLayoutBuilder::Group<>(tab0, B_VERTICAL, B_USE_DEFAULT_SPACING)
			.SetInsets(B_USE_WINDOW_SPACING)
			.AddGroup(B_HORIZONTAL, B_USE_HALF_ITEM_SPACING)
				.Add(textCtrl, 1.0f)
				.Add(clearBtn)
			.End()
			.AddGroup(B_HORIZONTAL, B_USE_HALF_ITEM_SPACING)
				.Add(primaryBtn)
				.Add(stdBtn)
				.Add(compactBtn)
				.AddGlue()
			.End()
			.Add(new BSeparatorView(B_HORIZONTAL))
			.AddGroup(B_HORIZONTAL, B_USE_DEFAULT_SPACING)
				.Add(checkBoxGroup, 1.0f)
				.Add(radioGroup, 1.0f)
			.End()
			.Add(slider)
			.AddGroup(B_HORIZONTAL, B_USE_HALF_ITEM_SPACING)
				.Add(statusBar, 1.0f)
				.Add(barDec)
				.Add(barInc)
			.End()
			.AddGlue();

		fTabView->AddTab(tab0);

		// ---- Tab 1: Menus & Lists ----
		BView* tab1 = new BView(noText ? "                    " : "Menus & Lists", B_WILL_DRAW);
		tab1->SetViewUIColor(B_PANEL_BACKGROUND_COLOR);

		BPopUpMenu* popup = new BPopUpMenu("HiDPI (2x)");
		popup->AddItem(new BMenuItem("Standard (1x)", NULL));
		BMenuItem* hidpiItem = new BMenuItem("HiDPI (2x)", NULL);
		hidpiItem->SetMarked(true);
		popup->AddItem(hidpiItem);
		popup->AddItem(new BMenuItem("Ultra HiDPI (2.5x)", NULL));
		popup->AddSeparatorItem();
		BMenuItem* expItem = new BMenuItem("Experimental (3x)", NULL);
		expItem->SetEnabled(false);
		popup->AddItem(expItem);

		BMenuField* menuField = new BMenuField("scale", "Display scale:", popup);

		BOutlineListView* outline = new BOutlineListView("outline");
		BListItem* rootItem = new BStringItem("RenkuOS", 0, true);
		BListItem* sysItem = new BStringItem("system", 1, true);
		BListItem* homeItem = new BStringItem("home", 1, true);
		BListItem* docsItem = new BStringItem("Documents", 2, false);
		outline->AddItem(rootItem);
		outline->AddItem(sysItem);
		outline->AddItem(new BStringItem("apps", 2, true));
		outline->AddItem(new BStringItem("preferences", 2, true));
		outline->AddItem(homeItem);
		outline->AddItem(new BStringItem("Desktop", 2, true));
		outline->AddItem(docsItem);
		outline->AddItem(new BStringItem("Notes.txt", 3, true));
		outline->AddItem(new BStringItem("Trash", 0, true));
		outline->Collapse(docsItem);
		outline->Select(0);
		BScrollView* outlineScroll = new BScrollView("outline_scroll", outline, 0, false, true);

		BListView* listView = new BListView("list");
		for (int i = 1; i <= 18; i++) {
			BString s;
			s.SetToFormat("Interface Kit Sample Row #%02d", i);
			listView->AddItem(new BStringItem(s.String()));
		}
		listView->Select(0);
		BScrollView* listScroll = new BScrollView("list_scroll", listView, 0, false, true);

		BLayoutBuilder::Group<>(tab1, B_VERTICAL, B_USE_DEFAULT_SPACING)
			.SetInsets(B_USE_WINDOW_SPACING)
			.AddGroup(B_HORIZONTAL)
				.Add(menuField)
				.AddGlue()
			.End()
			.AddGroup(B_HORIZONTAL, B_USE_DEFAULT_SPACING)
				.AddGroup(B_VERTICAL, B_USE_HALF_ITEM_SPACING)
					.Add(new BStringView("l1", "BOutlineListView (click > / v to collapse)"))
					.Add(outlineScroll, 1.0f)
				.End()
				.AddGroup(B_VERTICAL, B_USE_HALF_ITEM_SPACING)
					.Add(new BStringView("l2", "BListView + BScrollBar (drag thumb or scroll)"))
					.Add(listScroll, 1.0f)
				.End()
			.End();

		fTabView->AddTab(tab1);

		// ---- Tab 2: Alerts & Dialogs ----
		BView* tab2 = new BView(noText ? "                      " : "Alerts & Dialogs", B_WILL_DRAW);
		tab2->SetViewUIColor(B_PANEL_BACKGROUND_COLOR);

		BButton* infoBtn = new BButton("info", "Info Alert", new BMessage(MSG_BTN_INFO));
		BButton* ideaBtn = new BButton("idea", "Idea Alert", new BMessage(MSG_BTN_IDEA));
		BButton* warnBtn = new BButton("warn", "Warning Alert", new BMessage(MSG_BTN_WARN));
		warnBtn->MakeDefault(true);
		BButton* stopBtn = new BButton("stop", "Stop Alert", new BMessage(MSG_BTN_STOP));

		BLayoutBuilder::Group<>(tab2, B_VERTICAL, B_USE_DEFAULT_SPACING)
			.SetInsets(B_USE_WINDOW_SPACING)
			.Add(new BStringView("al_lbl",
				"Trigger authentic Haiku BAlert dialogs with left icon stripe:"))
			.AddGroup(B_HORIZONTAL, B_USE_HALF_ITEM_SPACING)
				.Add(infoBtn)
				.Add(ideaBtn)
				.Add(warnBtn)
				.Add(stopBtn)
				.AddGlue()
			.End()
			.AddGlue();

		fTabView->AddTab(tab2);

		if (initialTab >= 0 && initialTab < fTabView->CountTabs())
			fTabView->Select(initialTab);

		BLayoutBuilder::Group<>(this, B_VERTICAL)
			.SetInsets(B_USE_WINDOW_SPACING)
			.Add(fTabView);

		if (initialTab == 0) {
			primaryBtn->MakeDefault(true);
			textCtrl->MakeFocus(true);
			if (!noText)
				textCtrl->TextView()->Select(19, 19);
		}
	}

	void Show() override
	{
		BWindow::Show();
		if (fShowAlert)
			PostMessage(MSG_SHOW_ALERT_TIMER);
	}

	void MessageReceived(BMessage* msg) override
	{
		switch (msg->what) {
			case MSG_SHOW_ALERT_TIMER:
			case MSG_BTN_WARN: {
				BAlert* alert = new BAlert("Restart app_server?",
					"Applying a new ControlLook theme requires restarting active desktop views.",
					"Cancel", "Apply Later", "Restart",
					B_WIDTH_AS_USUAL, B_WARNING_ALERT);
				alert->Go(NULL);
				break;
			}
			case MSG_BTN_INFO: {
				BAlert* alert = new BAlert("Package Installed",
					"RenkuSpotLight 0.1.0 is now active in Deskbar.",
					"OK", NULL, NULL, B_WIDTH_AS_USUAL, B_INFO_ALERT);
				alert->Go(NULL);
				break;
			}
			case MSG_BTN_IDEA: {
				BAlert* alert = new BAlert("Tip: Global Shortcut",
					"Press Alt+Space anywhere on the desktop to summon Spotlight.",
					"OK", NULL, NULL, B_WIDTH_AS_USUAL, B_IDEA_ALERT);
				alert->Go(NULL);
				break;
			}
			case MSG_BTN_STOP: {
				BAlert* alert = new BAlert("Permission Denied",
					"Cannot write to read-only /boot/system/apps volume.",
					"OK", NULL, NULL, B_WIDTH_AS_USUAL, B_STOP_ALERT);
				alert->Go(NULL);
				break;
			}
			default:
				BWindow::MessageReceived(msg);
		}
	}

private:
	BTabView* fTabView;
	bool fShowAlert;
	bool fNoText;
};

int
main(int argc, char** argv)
{
	int initialTab = 0;
	bool showAlert = false;
	bool borderless = false;
	bool noText = false;
	for (int i = 1; i < argc; i++) {
		if (strcmp(argv[i], "--tab") == 0 && i + 1 < argc) {
			initialTab = atoi(argv[++i]);
		} else if (strcmp(argv[i], "--show-alert") == 0) {
			showAlert = true;
		} else if (strcmp(argv[i], "--borderless") == 0) {
			borderless = true;
		} else if (strcmp(argv[i], "--no-text") == 0) {
			noText = true;
		}
	}

	BApplication app("application/x-vnd.RenkuOS-KitNativeGallery");
	NativeGalleryWindow* win = new NativeGalleryWindow(initialTab, showAlert, borderless, noText);
	win->Show();
	app.Run();
	return 0;
}

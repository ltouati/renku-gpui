// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use std::time::{Duration, Instant};

use gpui::{ParentElement, Styled, div, px};
use renku_kit::animation::{
    AnimColor, AnimRect, Animatable, Animated, Curve, Edge, KeyframeTimeline, Motion,
    PhaseSequence, RenkuAnimateExt, RepeatMode, Spring, Transition, ms, secs, with_animation,
};
use renku_kit::{animatable_struct, keyframes};

animatable_struct! {
    /// Custom multi-field pose derived via `animatable_struct!`.
    pub struct CardPose {
        pub offset_x: f32,
        pub opacity: f32,
        pub height: f32,
    }
}

#[test]
fn curves_hit_exact_endpoints_and_cubic_bezier_is_accurate() {
    let curves = [
        Curve::Linear,
        Curve::EaseIn,
        Curve::EaseOut,
        Curve::EaseInOut,
        Curve::EaseInQuad,
        Curve::EaseOutQuad,
        Curve::EaseInOutQuad,
        Curve::EaseInCubic,
        Curve::EaseOutCubic,
        Curve::EaseInOutCubic,
        Curve::EaseOutQuint,
        Curve::EaseOutBack,
        Curve::CubicBezier(0.2, 0.8, 0.2, 1.0),
    ];

    for curve in curves {
        assert!(
            curve.sample(0.0).abs() < 1e-4,
            "{curve:?} at 0.0 was {}",
            curve.sample(0.0)
        );
        assert!(
            (curve.sample(1.0) - 1.0).abs() < 1e-4,
            "{curve:?} at 1.0 was {}",
            curve.sample(1.0)
        );
        assert!(curve.sample(0.5).is_finite());
    }

    // EaseIn starts slow (midpoint < 0.5), EaseOut starts fast (midpoint > 0.5).
    assert!(Curve::EaseIn.sample(0.5) < 0.45);
    assert!(Curve::EaseOut.sample(0.5) > 0.55);
    assert!((Curve::EaseInOut.sample(0.5) - 0.5).abs() < 0.02);

    // EaseOutBack overshoots past 1.0 before settling at 1.0.
    assert!(Curve::EaseOutBack.sample(0.7) > 1.0);

    // Steep / degenerate bezier and non-finite inputs remain finite and bounded.
    let steep = Curve::CubicBezier(0.0, 1.0, 0.0, 1.0);
    assert!(steep.sample(0.25).is_finite());
    assert!(Curve::EaseOut.sample(f32::NAN).is_finite());
    assert_eq!(Curve::EaseOut.sample(-2.0), 0.0);
    assert_eq!(Curve::EaseOut.sample(5.0), 1.0);
}

#[test]
fn perceptual_spring_matches_swiftui_damping_regimes() {
    // bounce == 0.0 => critically damped (zeta ~= 1.0, no overshoot)
    let smooth = Spring::new(secs(0.4), 0.0);
    let (_, zeta_smooth) = smooth.to_gpui_config().canonical();
    assert!((zeta_smooth - 1.0).abs() < 1e-3);

    // bounce > 0.0 => underdamped (zeta = 1 - bounce)
    let bouncy = Spring::new(secs(0.4), 0.35);
    let (_, zeta_bouncy) = bouncy.to_gpui_config().canonical();
    assert!((zeta_bouncy - 0.65).abs() < 1e-3);

    // bounce < 0.0 => overdamped (zeta = 1 / (1 + bounce) > 1)
    let flat = Spring::new(secs(0.4), -0.5);
    let (_, zeta_flat) = flat.to_gpui_config().canonical();
    assert!((zeta_flat - 2.0).abs() < 1e-3);

    // Presets and invalid parameters always yield finite, positive physical params.
    for s in [
        Spring::snappy(),
        Spring::smooth(),
        Spring::bouncy(),
        Spring::gentle(),
        Spring::interactive(),
        Spring::new(Duration::ZERO, f32::NAN),
        Spring::new(secs(f32::INFINITY), 99.0),
        Spring::new(secs(-5.0), -99.0),
        Spring::physics(f32::NAN, -1.0, 0.0),
    ] {
        assert!(s.stiffness().is_finite() && s.stiffness() > 0.0);
        assert!(s.damping().is_finite() && s.damping() > 0.0);
        assert!(s.mass().is_finite() && s.mass() > 0.0);
    }
}

#[test]
fn with_animation_drives_multiple_animated_values_and_preserves_spring_velocity() {
    let mut x = Animated::new(0.0_f32);
    let mut alpha = Animated::new(0.0_f32);
    let t0 = Instant::now();

    with_animation(Motion::bouncy(), |anim| {
        anim.set(&mut x, 100.0);
        anim.set_with(&mut alpha, 1.0, Motion::ease_out(ms(200)));
    });

    assert!(x.is_animating());
    assert!(alpha.is_animating());

    // First sample stamps t0 lazily at start pose.
    assert!((x.sample_at(t0, false) - 0.0).abs() < 1e-4);
    assert!((alpha.sample_at(t0, false) - 0.0).abs() < 1e-4);

    // Advance 60ms: both progress smoothly forward.
    let t1 = t0 + ms(60);
    let x1 = x.sample_at(t1, false);
    let a1 = alpha.sample_at(t1, false);
    assert!(x1 > 5.0 && x1 < 100.0, "x1={x1}");
    assert!(a1 > 0.1 && a1 < 1.0, "a1={a1}");

    // Mid-flight retarget back to 0.0: spring preserves positive velocity briefly!
    with_animation(Motion::bouncy(), |anim| {
        anim.set(&mut x, 0.0);
        anim.set_with(&mut alpha, 0.0, Motion::ease_out(ms(200)));
    });
    let t2 = t1 + ms(5);
    let x2 = x.sample_at(t2, false);
    assert!(
        x2 > x1,
        "spring retarget should preserve forward velocity momentarily: x1={x1}, x2={x2}"
    );
    // Curve retarget starts smoothly from a1 with zero jump.
    let a2 = alpha.sample_at(t1, false);
    assert!((a2 - a1).abs() < 1e-4, "curve retarget jumped: a1={a1}, a2={a2}");

    // Advance far enough to settle both.
    let t_end = t1 + secs(3.0);
    assert!((x.sample_at(t_end, false) - 0.0).abs() < 1e-3);
    assert!((alpha.sample_at(t_end, false) - 0.0).abs() < 1e-3);
    assert!(x.is_settled());
    assert!(alpha.is_settled());
    assert!(x.take_completed());
    assert!(!x.take_completed(), "take_completed must fire only once");
}

#[test]
fn animated_respects_delay_speed_repeat_warmup_max_step_and_reduce_motion() {
    let t0 = Instant::now();

    // Delay + speed
    let mut delayed = Animated::new(0.0_f32);
    delayed.animate_to(10.0, Motion::linear(ms(200)).delay(ms(100)).speed(2.0));
    assert_eq!(delayed.sample_at(t0, false), 0.0);
    assert_eq!(delayed.sample_at(t0 + ms(80), false), 0.0);
    assert!(delayed.is_animating());
    // At t0 + 150ms => 50ms past delay, speed 2x => 100ms / 200ms => 5.0
    assert!((delayed.sample_at(t0 + ms(150), false) - 5.0).abs() < 1e-2);
    // At t0 + 200ms => 100ms past delay, speed 2x => 200ms / 200ms => 10.0 (settled)
    assert!((delayed.sample_at(t0 + ms(200), false) - 10.0).abs() < 1e-2);
    assert!(delayed.is_settled());

    // Repeat with autoreverse (2 cycles = forward then back to start)
    let mut pingpong = Animated::new(0.0_f32);
    pingpong.animate_to(100.0, Motion::linear(ms(100)).repeat_count(2, true));
    assert_eq!(pingpong.sample_at(t0, false), 0.0);
    assert!((pingpong.sample_at(t0 + ms(100), false) - 100.0).abs() < 1e-2);
    assert!((pingpong.sample_at(t0 + ms(150), false) - 50.0).abs() < 1e-2);
    assert!((pingpong.sample_at(t0 + ms(200), false) - 0.0).abs() < 1e-2);
    assert!(pingpong.is_settled());

    // Warmup frames + max_step protect against Frame-1/Frame-2 GPU upload stalls
    let mut guarded = Animated::new(0.0_f32);
    guarded.animate_to(
        100.0,
        Motion::linear(ms(200)).warmup_frames(2).max_step(ms(20)),
    );
    assert_eq!(guarded.sample_at(t0, false), 0.0); // mount stamp
    assert_eq!(guarded.sample_at(t0 + ms(50), false), 0.0); // warmup 1
    assert_eq!(guarded.sample_at(t0 + ms(120), false), 0.0); // warmup 2
    // Huge 500ms stall is clamped to 20ms => progress = 20/200 = 10.0 (not teleported to 100!)
    let after_stall = guarded.sample_at(t0 + ms(620), false);
    assert!(
        (after_stall - 10.0).abs() < 1e-2,
        "stall should be clamped to 10.0, got {after_stall}"
    );

    // Reduce motion snaps immediately with zero extra frames
    let mut reduced = Animated::new(0.0_f32);
    reduced.animate_to(42.0, Motion::snappy().delay(ms(500)));
    assert_eq!(reduced.sample_at(t0, true), 42.0);
    assert!(reduced.is_settled());
    assert!(reduced.take_completed());
}

#[test]
fn animatable_color_rect_and_custom_struct_interpolate_cleanly() {
    let black = AnimColor::rgb(0x000000);
    let white = AnimColor::rgb(0xFFFFFF);
    let mid = black.lerp(&white, 0.5);
    assert_eq!(mid.to_hex_rgb(), 0x808080);

    let r0 = AnimRect::new(0.0, 10.0, 100.0, 50.0);
    let r1 = AnimRect::new(20.0, 30.0, 200.0, 150.0);
    let rm = r0.lerp(&r1, 0.5);
    assert_eq!(rm, AnimRect::new(10.0, 20.0, 150.0, 100.0));

    let p0 = CardPose {
        offset_x: 0.0,
        opacity: 1.0,
        height: 80.0,
    };
    let p1 = CardPose {
        offset_x: -340.0,
        opacity: 0.0,
        height: 0.0,
    };
    let mut anim_pose = Animated::new(p0);
    let t0 = Instant::now();
    anim_pose.animate_to(p1, Motion::linear(ms(200)));
    let _ = anim_pose.sample_at(t0, false);
    let half = anim_pose.sample_at(t0 + ms(100), false);
    assert!((half.offset_x - (-170.0)).abs() < 1e-2);
    assert!((half.opacity - 0.5).abs() < 1e-2);
    assert!((half.height - 40.0).abs() < 1e-2);
}

#[test]
fn keyframes_macro_supports_sequential_and_normalized_forms() {
    // Sequential SwiftUI KeyframeTrack style
    let exit_slide = keyframes![
        0.0_f32,
        to -340.0_f32 over ms(220) with Curve::EaseOutCubic,
        hold ms(180),
    ];
    assert_eq!(exit_slide.total_duration(), ms(400));
    assert!((exit_slide.sample(Duration::ZERO) - 0.0).abs() < 1e-4);
    let mid_slide = exit_slide.sample(ms(110));
    assert!(mid_slide < -200.0 && mid_slide > -340.0);
    assert!((exit_slide.sample(ms(220)) - (-340.0)).abs() < 1e-2);
    assert!((exit_slide.sample(ms(350)) - (-340.0)).abs() < 1e-2);
    assert!(!exit_slide.is_finished(ms(399)));
    assert!(exit_slide.is_finished(ms(400)));

    // Normalized stop style
    let pulse = keyframes! {
        duration: ms(300),
        0.0 => 0.0_f32,
        0.5 => 1.0_f32 with Curve::Linear,
        1.0 => 0.0_f32 with Curve::Linear,
    };
    assert_eq!(pulse.total_duration(), ms(300));
    assert!((pulse.sample(ms(75)) - 0.5).abs() < 1e-3);
    assert!((pulse.sample(ms(150)) - 1.0).abs() < 1e-3);
    assert!((pulse.sample(ms(225)) - 0.5).abs() < 1e-3);
    assert!((pulse.sample(ms(300)) - 0.0).abs() < 1e-3);

    // Repeating keyframe wraps cleanly
    let looping = KeyframeTimeline::new(0.0_f32)
        .then(10.0, ms(100), Curve::Linear)
        .repeat(true)
        .autoreverses(true);
    assert!(!looping.is_finished(secs(10.0)));
    assert!((looping.sample(ms(150)) - 5.0).abs() < 1e-2);

    // Single-stop trailing comma, indexed expressions, and array literal stops
    let single = keyframes![42.0_f32,];
    assert_eq!(single.sample(Duration::ZERO), 42.0);
    let vals = [0.0_f32, 100.0_f32];
    let indexed = keyframes! {
        duration: ms(200),
        0.0 => vals[0],
        1.0 => vals[1] with Curve::Linear,
    };
    assert!((indexed.sample(ms(100)) - 50.0).abs() < 1e-2);
    let arr_tl = keyframes! {
        duration: ms(200),
        0.0 => [0.0_f32, 10.0_f32],
        1.0 => [100.0_f32, 30.0_f32] with Curve::Linear,
    };
    assert_eq!(arr_tl.sample(ms(100)), [50.0, 20.0]);
}

#[test]
fn phase_sequence_steps_through_ordered_phases_and_signals_completion() {
    let mut hop = PhaseSequence::new([0.0_f32, -16.0, 0.0], Motion::linear(ms(100)));
    let t0 = Instant::now();
    hop.start();
    assert_eq!(hop.current_index(), 0);
    assert!((hop.sample_at(t0, false) - 0.0).abs() < 1e-4);

    // Mid phase 0->1
    let v1 = hop.sample_at(t0 + ms(50), false);
    assert!((v1 - (-8.0)).abs() < 1e-2);

    // Finish phase 0->1, advance into phase 1->2
    let v2 = hop.sample_at(t0 + ms(100), false);
    assert!((v2 - (-16.0)).abs() < 1e-2);
    assert!(hop.is_animating());

    let v3 = hop.sample_at(t0 + ms(150), false);
    assert!((v3 - (-8.0)).abs() < 1e-2);

    let v4 = hop.sample_at(t0 + ms(200), false);
    assert!((v4 - 0.0).abs() < 1e-2);
    assert!(!hop.is_animating());
    assert!(hop.take_completed());
    assert!(!hop.take_completed());
}

#[test]
fn transitions_and_fluent_element_sugar_compose_cleanly() {
    let pop_in = Transition::move_edge(Edge::Top, 16.0).combined(Transition::opacity());
    let toast_tx = Transition::asymmetric(
        pop_in.clone(),
        Transition::move_edge(Edge::Leading, 320.0)
            .combined(Transition::opacity())
            .combined(Transition::collapse_height(88.0)),
    );

    // Applying transition directly to a GPUI Styled element mutates style without panicking.
    let mut styled_mid = toast_tx.apply(div().w(px(200.0)), 0.5, false);
    assert!(styled_mid.style().opacity.unwrap() > 0.0);
    assert!(styled_mid.style().opacity.unwrap() < 1.0);

    // Fluent multi-track `.animated(id, motion)` chain + `ParentElement` forwarding.
    let _card = div()
        .w(px(240.0))
        .animated("demo-card", Motion::snappy())
        .opacity(1.0)
        .offset((0.0, 0.0))
        .bg(0x336698_u32)
        .height(120.0)
        .motion(Motion::ease_out(ms(180)))
        .rounded_from(0.0, 8.0)
        .border_color_from(0x000000_u32, 0x336698_u32)
        .offset_x_from(-8.0, 0.0)
        .offset_y_from(-4.0, 0.0)
        .transition(true, pop_in.clone())
        .child(div().child("Nested child after .animated()"));

    // Direct one-liner shortcuts on any Div / Styled element.
    let _fade = div().animate_opacity("fade", 0.8, Motion::ease_out(ms(160)));
    let _slide = div().animate_offset("slide", (-12.0, 4.0), Motion::snappy());
    let _size = div().animate_size("size", (160.0, 96.0), Motion::smooth());
    let _bg = div().animate_bg("bg", AnimColor::rgb(0x2B2B2B), Motion::smooth());
    let _tx = div().with_transition("toast", true, toast_tx, Motion::snappy());
    let _appear = div().with_appear_transition("popover", pop_in, Motion::snappy());
    let _custom = div().animate("custom", 12.0_f32, Motion::bouncy(), |el, v| {
        el.relative().left(px(v))
    });
    let tl = keyframes![0.0_f32, to 10.0_f32 over ms(120)];
    let _kf = div().with_keyframes("kf", 1u32, tl, |el, x| el.relative().left(px(x)));
    let _ph = div().with_phases("ph", 1u32, [0.0_f32, -8.0, 0.0], Motion::snappy(), |el, y| {
        el.relative().top(px(y))
    });

    // Motion mode metadata sanity.
    assert_eq!(
        Motion::linear(ms(100)).repeat_forever(true).repeat_mode(),
        RepeatMode::Forever { autoreverses: true }
    );
}

#[test]
fn adversarial_nan_infinite_and_deep_transition_inputs_never_panic_or_loop() {
    let t0 = Instant::now();
    let mut anim = Animated::new(f32::NAN);
    assert!(anim.value().is_finite());

    anim.animate_to(
        f32::INFINITY,
        Motion::spring(secs(f32::NAN), f32::INFINITY)
            .delay(secs(f32::NAN))
            .speed(f32::NEG_INFINITY)
            .epsilon(f32::NAN),
    );
    let sampled = anim.sample_at(t0 + ms(16), false);
    assert!(sampled.is_finite());

    // Zero repeat count settles immediately.
    let mut zero_rep = Animated::new(0.0_f32);
    zero_rep.animate_to(5.0, Motion::linear(ms(100)).repeat_count(0, false));
    assert_eq!(zero_rep.sample_at(t0, false), 5.0);
    assert!(zero_rep.is_settled());

    // Deeply nested Transition::combined is depth-guarded against stack overflow.
    let mut deep = Transition::opacity();
    for _ in 0..64 {
        deep = deep.combined(Transition::offset(f32::NAN, f32::INFINITY));
    }
    let _ = deep.apply(div(), f32::NAN, true);
}

#[test]
fn animated_kit_widget_wrappers_handle_edge_cases_and_invariants() {
    use renku_kit::{
        AlertState, AlertType, HaikuTheme, MenuFieldState, MenuItem, StatusBarState, TabViewState,
        renku_alert_modal_animated, renku_popup_menu_animated, renku_popup_menu_items_animated,
        renku_status_bar_animated, renku_tab_view_animated,
    };

    let theme = HaikuTheme::default();

    // Status bar: 0%, sub-2px (<2px threshold), mid, 100%, and adversarial widths.
    for val in [0.0_f32, 0.5, 42.0, 100.0] {
        let mut status = StatusBarState::new("Downloading...", 100.0);
        status.set_value(val);
        for w in [240.0_f32, 0.0, -10.0, f32::NAN, f32::INFINITY] {
            let _ = renku_status_bar_animated("sb-anim", &theme, &status, w, None);
        }
    }

    // Alert modal: renders across all alert types including empty buttons.
    let empty_alert = AlertState::new(AlertType::Empty, "", "Bare notice", vec![]);
    let _ = renku_alert_modal_animated("al-empty", &theme, &empty_alert, |_, _, _, _| {});
    for kind in [
        AlertType::Empty,
        AlertType::Info,
        AlertType::Warning,
        AlertType::Stop,
    ] {
        let alert = AlertState::new(
            kind,
            "Update Ready",
            "Install the new release?",
            vec!["Cancel".into(), "Install".into()],
        );
        let _ = renku_alert_modal_animated("al-anim", &theme, &alert, |_, _, _, _| {});
    }

    // Popup menu (state-backed & slice-backed) including adversarial widths
    // and confirming the outer wrapper never clips top borders/corners.
    let items = vec![
        MenuItem::action("One"),
        MenuItem::Separator,
        MenuItem::disabled("Two"),
    ];
    let menu = MenuFieldState::new(items.clone());
    for w in [180.0_f32, 0.0, -5.0, f32::NAN, f32::INFINITY] {
        let mut pm = renku_popup_menu_animated("pm-anim", &theme, &menu, w, |_, _, _, _| {});
        assert!(pm.style().overflow.y.is_none());
        let mut pmi = renku_popup_menu_items_animated(
            "pmi-anim",
            &theme,
            &items,
            Some(0),
            w,
            |_, _, _, _| {},
        );
        assert!(pmi.style().overflow.y.is_none());
    }

    // Tab view: initial mount and switched tab index both build cleanly.
    let mut tabs = TabViewState::new(vec!["General".into(), "Advanced".into()]);
    let _ = renku_tab_view_animated("tv-anim", &theme, &tabs, |_, _, _, _| {}, div());
    tabs.select(1);
    let _ = renku_tab_view_animated("tv-anim", &theme, &tabs, |_, _, _, _| {}, div());
}

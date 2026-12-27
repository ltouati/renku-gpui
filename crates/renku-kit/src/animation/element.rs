// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Fluent SwiftUI-inspired GPUI element animation modifiers ([`RenkuAnimateExt`]
//! and [`AnimatedElement`]).

use std::any::TypeId;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement, Pixels, Styled, Window, px,
};
use smallvec::SmallVec;

use super::animatable::{AnimColor, Animatable, MAX_ANIM_CHANNELS};
use super::curve::{Motion, sanitize_finite};
use super::timeline::{
    KeyframeTimeline, MAX_LAYOUT_PX, MAX_PHASE_COUNT, PhaseSequence, Transition, apply_offset,
};
use super::value::ChannelAnimator;

const MAX_TRACKS_PER_ELEMENT: usize = 32;

/// Unique key matching persisted element animation state across renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrackKey {
    kind: TrackKind,
    occurrence: u16,
    type_id: TypeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackKind {
    Opacity,
    Offset,
    OffsetX,
    OffsetY,
    Width,
    Height,
    Size,
    Bg,
    BorderColor,
    Rounded,
    Transition,
    CustomValue,
    Keyframes,
    Phases,
}

enum TrackState {
    Value(ChannelAnimator),
    Transition {
        animator: ChannelAnimator,
        inserting: bool,
        last_visible: bool,
    },
    Keyframes {
        trigger_hash: Option<u64>,
        started_at: Option<Instant>,
        playing: bool,
        has_triggered: bool,
    },
    Phases {
        trigger_hash: Option<u64>,
        has_triggered: bool,
        sequence: PhaseSequence<[f32; MAX_ANIM_CHANNELS]>,
    },
}

struct PersistedTrack {
    key: TrackKey,
    state: TrackState,
    last_frame: u64,
}

struct ElementAnimState {
    frame_gen: u64,
    entries: SmallVec<[PersistedTrack; 4]>,
}

impl ElementAnimState {
    fn new() -> Self {
        Self {
            frame_gen: 0,
            entries: SmallVec::new(),
        }
    }

    fn begin_frame(&mut self) -> u64 {
        self.frame_gen = self.frame_gen.wrapping_add(1);
        self.frame_gen
    }

    fn prune_unseen(&mut self, current_gen: u64) {
        self.entries.retain(|entry| entry.last_frame == current_gen);
    }

    fn get_or_insert_slot(
        &mut self,
        key: TrackKey,
        current_gen: u64,
        init: impl FnOnce() -> TrackState,
    ) -> &mut TrackState {
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            self.entries[pos].last_frame = current_gen;
            return &mut self.entries[pos].state;
        }
        if self.entries.len() >= MAX_TRACKS_PER_ELEMENT
            && let Some((oldest_idx, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_frame)
        {
            self.entries.remove(oldest_idx);
        }
        self.entries.push(PersistedTrack {
            key,
            state: init(),
            last_frame: current_gen,
        });
        let last = self.entries.len() - 1;
        &mut self.entries[last].state
    }
}

fn ensure_value_animator(
    slot: &mut TrackState,
    channels: usize,
    target_ch: [f32; MAX_ANIM_CHANNELS],
) -> Option<&mut ChannelAnimator> {
    let clamped = ChannelAnimator::clamped_channels(channels);
    if !matches!(slot, TrackState::Value(a) if a.channels() == clamped) {
        *slot = TrackState::Value(ChannelAnimator::new(clamped, target_ch));
    }
    match slot {
        TrackState::Value(a) => Some(a),
        _ => None,
    }
}

/// Zero-allocation built-in styled property track stored inline inside
/// [`AnimatedElement`] (avoids per-frame `Box<dyn ...>` allocations on hot paths).
enum StyledTrack {
    Opacity {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    Offset {
        initial: Option<(f32, f32)>,
        target: (f32, f32),
        motion: Motion,
    },
    OffsetX {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    OffsetY {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    Width {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    Height {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    Size {
        initial: Option<(f32, f32)>,
        target: (f32, f32),
        motion: Motion,
    },
    Bg {
        initial: Option<AnimColor>,
        target: AnimColor,
        motion: Motion,
    },
    BorderColor {
        initial: Option<AnimColor>,
        target: AnimColor,
        motion: Motion,
    },
    Rounded {
        initial: Option<f32>,
        target: f32,
        motion: Motion,
    },
    Transition {
        visible: bool,
        appear_from_hidden: bool,
        transition: Transition,
        motion: Motion,
    },
}

impl StyledTrack {
    fn kind(&self) -> TrackKind {
        match self {
            Self::Opacity { .. } => TrackKind::Opacity,
            Self::Offset { .. } => TrackKind::Offset,
            Self::OffsetX { .. } => TrackKind::OffsetX,
            Self::OffsetY { .. } => TrackKind::OffsetY,
            Self::Width { .. } => TrackKind::Width,
            Self::Height { .. } => TrackKind::Height,
            Self::Size { .. } => TrackKind::Size,
            Self::Bg { .. } => TrackKind::Bg,
            Self::BorderColor { .. } => TrackKind::BorderColor,
            Self::Rounded { .. } => TrackKind::Rounded,
            Self::Transition { .. } => TrackKind::Transition,
        }
    }

    fn value_type_id(&self) -> TypeId {
        match self {
            Self::Opacity { .. }
            | Self::OffsetX { .. }
            | Self::OffsetY { .. }
            | Self::Width { .. }
            | Self::Height { .. }
            | Self::Rounded { .. } => TypeId::of::<f32>(),
            Self::Offset { .. } | Self::Size { .. } => TypeId::of::<(f32, f32)>(),
            Self::Bg { .. } | Self::BorderColor { .. } => TypeId::of::<AnimColor>(),
            Self::Transition { .. } => TypeId::of::<Transition>(),
        }
    }

    fn step_and_apply<E: Styled>(
        self,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool) {
        match self {
            Self::Opacity {
                initial,
                target,
                motion,
            } => {
                let (v, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.opacity(sanitize_finite(v, 1.0).clamp(0.0, 1.0)), active)
            }
            Self::Offset {
                initial,
                target,
                motion,
            } => {
                let ((dx, dy), active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (apply_offset(el, dx, dy), active)
            }
            Self::OffsetX {
                initial,
                target,
                motion,
            } => {
                let (dx, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (apply_offset(el, dx, 0.0), active)
            }
            Self::OffsetY {
                initial,
                target,
                motion,
            } => {
                let (dy, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (apply_offset(el, 0.0, dy), active)
            }
            Self::Width {
                initial,
                target,
                motion,
            } => {
                let (w, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.w(px(clamp_non_neg_px(w))), active)
            }
            Self::Height {
                initial,
                target,
                motion,
            } => {
                let (h, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.h(px(clamp_non_neg_px(h))), active)
            }
            Self::Size {
                initial,
                target,
                motion,
            } => {
                let ((w, h), active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (
                    el.w(px(clamp_non_neg_px(w))).h(px(clamp_non_neg_px(h))),
                    active,
                )
            }
            Self::Bg {
                initial,
                target,
                motion,
            } => {
                let (c, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.bg(c.to_rgba()), active)
            }
            Self::BorderColor {
                initial,
                target,
                motion,
            } => {
                let (c, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.border_color(c.to_rgba()), active)
            }
            Self::Rounded {
                initial,
                target,
                motion,
            } => {
                let (r, active) = step_typed_value(
                    initial,
                    target,
                    motion,
                    state,
                    key,
                    frame_gen,
                    now,
                    reduce_motion,
                );
                (el.rounded(px(clamp_non_neg_px(r))), active)
            }
            Self::Transition {
                visible,
                appear_from_hidden,
                transition,
                motion,
            } => step_transition_track(
                el,
                visible,
                appear_from_hidden,
                transition,
                motion,
                state,
                key,
                frame_gen,
                now,
                reduce_motion,
            ),
        }
    }

    fn apply_static<E: Styled>(self, el: E) -> E {
        match self {
            Self::Opacity { target, .. } => {
                el.opacity(sanitize_finite(target, 1.0).clamp(0.0, 1.0))
            }
            Self::Offset { target: (x, y), .. } => apply_offset(el, x, y),
            Self::OffsetX { target, .. } => apply_offset(el, target, 0.0),
            Self::OffsetY { target, .. } => apply_offset(el, 0.0, target),
            Self::Width { target, .. } => el.w(px(clamp_non_neg_px(target))),
            Self::Height { target, .. } => el.h(px(clamp_non_neg_px(target))),
            Self::Size { target: (w, h), .. } => {
                el.w(px(clamp_non_neg_px(w))).h(px(clamp_non_neg_px(h)))
            }
            Self::Bg { target, .. } => el.bg(target.to_rgba()),
            Self::BorderColor { target, .. } => el.border_color(target.to_rgba()),
            Self::Rounded { target, .. } => el.rounded(px(clamp_non_neg_px(target))),
            Self::Transition {
                visible,
                transition,
                ..
            } => {
                let p = if visible { 1.0 } else { 0.0 };
                transition.apply_with_settled(el, p, visible, true)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_typed_value<T: Animatable>(
    initial: Option<T>,
    target: T,
    motion: Motion,
    state: &mut ElementAnimState,
    key: TrackKey,
    frame_gen: u64,
    now: Instant,
    reduce_motion: bool,
) -> (T, bool) {
    let mut target_ch = [0.0_f32; MAX_ANIM_CHANNELS];
    target.to_channels(&mut target_ch);

    let slot = state.get_or_insert_slot(key, frame_gen, || {
        let mut start_ch = target_ch;
        if let Some(init_val) = initial {
            init_val.to_channels(&mut start_ch);
        }
        let mut animator = ChannelAnimator::new(T::CHANNELS, start_ch);
        if initial.is_some() {
            animator.animate_to(target_ch, motion);
        }
        TrackState::Value(animator)
    });

    let Some(animator) = ensure_value_animator(slot, T::CHANNELS, target_ch) else {
        return (target, false);
    };
    animator.sync_target_at(now, target_ch, motion, reduce_motion);
    let sampled = animator.sample_at(now, reduce_motion);
    let active = animator.is_active();
    (T::from_channels(&sampled), active)
}

#[allow(clippy::too_many_arguments)]
fn step_transition_track<E: Styled>(
    el: E,
    visible: bool,
    appear_from_hidden: bool,
    transition: Transition,
    motion: Motion,
    state: &mut ElementAnimState,
    key: TrackKey,
    frame_gen: u64,
    now: Instant,
    reduce_motion: bool,
) -> (E, bool) {
    let target_val = if visible { 1.0_f32 } else { 0.0_f32 };
    let mut target_ch = [0.0_f32; MAX_ANIM_CHANNELS];
    target_ch[0] = target_val;

    let slot = state.get_or_insert_slot(key, frame_gen, || {
        let mut start_ch = [0.0_f32; MAX_ANIM_CHANNELS];
        start_ch[0] = if appear_from_hidden && visible {
            0.0
        } else {
            target_val
        };
        let mut animator = ChannelAnimator::new(1, start_ch);
        if appear_from_hidden && visible {
            animator.animate_to(target_ch, motion);
        }
        TrackState::Transition {
            animator,
            inserting: visible,
            last_visible: visible,
        }
    });

    if !matches!(slot, TrackState::Transition { .. }) {
        *slot = TrackState::Transition {
            animator: ChannelAnimator::new(1, target_ch),
            inserting: visible,
            last_visible: visible,
        };
    }

    let TrackState::Transition {
        animator,
        inserting,
        last_visible,
    } = slot
    else {
        return (transition.apply_with_settled(el, target_val, visible, true), false);
    };

    if *last_visible != visible {
        let current_p = animator.current_channels()[0];
        // Only flip asymmetric insertion/removal branch when near an endpoint
        // or settled, preventing jarring mid-flight teleports on rapid toggles.
        if !animator.is_active() || current_p <= 0.01 || current_p >= 0.99 {
            *inserting = visible;
        }
        *last_visible = visible;
    }

    animator.sync_target_at(now, target_ch, motion, reduce_motion);
    let sampled = animator.sample_at(now, reduce_motion);
    let active = animator.is_active();
    let el = transition.apply_with_settled(el, sampled[0], *inserting, !active);
    (el, active)
}

#[inline]
fn clamp_non_neg_px(v: f32) -> f32 {
    sanitize_finite(v, 0.0).clamp(0.0, MAX_LAYOUT_PX)
}

trait CustomTrack<E> {
    fn kind(&self) -> TrackKind;
    fn value_type_id(&self) -> TypeId;
    fn step_and_apply(
        self: Box<Self>,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool);
    fn apply_static(self: Box<Self>, el: E) -> E;
}

struct ValueTrack<E, T: Animatable, F> {
    initial: Option<T>,
    target: T,
    motion: Motion,
    apply: F,
    _marker: std::marker::PhantomData<E>,
}

impl<E, T, F> CustomTrack<E> for ValueTrack<E, T, F>
where
    T: Animatable,
    F: FnOnce(E, T) -> E + 'static,
{
    fn kind(&self) -> TrackKind {
        TrackKind::CustomValue
    }

    fn value_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn step_and_apply(
        self: Box<Self>,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool) {
        let ValueTrack {
            initial,
            target,
            motion,
            apply,
            ..
        } = *self;
        let (val, active) = step_typed_value(
            initial,
            target,
            motion,
            state,
            key,
            frame_gen,
            now,
            reduce_motion,
        );
        (apply(el, val), active)
    }

    fn apply_static(self: Box<Self>, el: E) -> E {
        (self.apply)(el, self.target)
    }
}

struct KeyframeTrack<E, T: Animatable, F> {
    trigger_hash: Option<u64>,
    play_on_appear: bool,
    timeline: KeyframeTimeline<T>,
    apply: F,
    _marker: std::marker::PhantomData<E>,
}

impl<E, T, F> CustomTrack<E> for KeyframeTrack<E, T, F>
where
    T: Animatable,
    F: FnOnce(E, T) -> E + 'static,
{
    fn kind(&self) -> TrackKind {
        TrackKind::Keyframes
    }

    fn value_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn step_and_apply(
        self: Box<Self>,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool) {
        let KeyframeTrack {
            trigger_hash,
            play_on_appear,
            timeline,
            apply,
            ..
        } = *self;

        let auto_play = play_on_appear || timeline.is_repeating();
        let slot = state.get_or_insert_slot(key, frame_gen, || TrackState::Keyframes {
            trigger_hash,
            started_at: if auto_play { Some(now) } else { None },
            playing: auto_play,
            has_triggered: auto_play,
        });

        if !matches!(slot, TrackState::Keyframes { .. }) {
            *slot = TrackState::Keyframes {
                trigger_hash,
                started_at: if auto_play { Some(now) } else { None },
                playing: auto_play,
                has_triggered: auto_play,
            };
        }

        let TrackState::Keyframes {
            trigger_hash: stored_hash,
            started_at,
            playing,
            has_triggered,
        } = slot
        else {
            return (apply(el, timeline.start_value()), false);
        };

        if *stored_hash != trigger_hash {
            *stored_hash = trigger_hash;
            *started_at = Some(now);
            *playing = true;
            *has_triggered = true;
        }

        if reduce_motion {
            if timeline.is_repeating() || !*has_triggered {
                return (apply(el, timeline.start_value()), false);
            }
            *playing = false;
            return (apply(el, timeline.end_value()), false);
        }

        if timeline.is_repeating() && !*playing {
            *playing = true;
            *started_at = Some(now);
        }

        if !*playing {
            let val = if *has_triggered {
                timeline.end_value()
            } else {
                timeline.start_value()
            };
            return (apply(el, val), false);
        }

        let start = *started_at.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);
        let val = timeline.sample(elapsed);
        let finished = timeline.is_finished(elapsed);
        if finished {
            *playing = false;
        }
        (apply(el, val), !finished)
    }

    fn apply_static(self: Box<Self>, el: E) -> E {
        let val = if self.play_on_appear && !self.timeline.is_repeating() {
            self.timeline.end_value()
        } else {
            self.timeline.start_value()
        };
        (self.apply)(el, val)
    }
}

struct PhasesTrack<E, T: Animatable, F> {
    trigger_hash: Option<u64>,
    play_on_appear: bool,
    phases: SmallVec<[T; 4]>,
    motion: Motion,
    apply: F,
    _marker: std::marker::PhantomData<E>,
}

impl<E, T, F> CustomTrack<E> for PhasesTrack<E, T, F>
where
    T: Animatable,
    F: FnOnce(E, T) -> E + 'static,
{
    fn kind(&self) -> TrackKind {
        TrackKind::Phases
    }

    fn value_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn step_and_apply(
        self: Box<Self>,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool) {
        let PhasesTrack {
            trigger_hash,
            play_on_appear,
            phases,
            motion,
            apply,
            ..
        } = *self;

        let Some(&first) = phases.first() else {
            return (el, false);
        };

        let build_seq = |start_now: bool| {
            let channel_phases = phases.iter().map(|p| {
                let mut ch = [0.0_f32; MAX_ANIM_CHANNELS];
                p.to_channels(&mut ch);
                ch
            });
            let mut seq = PhaseSequence::new(channel_phases, motion);
            if start_now {
                seq.start();
            }
            seq
        };

        let slot = state.get_or_insert_slot(key, frame_gen, || TrackState::Phases {
            trigger_hash,
            has_triggered: play_on_appear,
            sequence: build_seq(play_on_appear),
        });

        if !matches!(slot, TrackState::Phases { .. }) {
            *slot = TrackState::Phases {
                trigger_hash,
                has_triggered: play_on_appear,
                sequence: build_seq(play_on_appear),
            };
        }

        let TrackState::Phases {
            trigger_hash: stored_hash,
            has_triggered,
            sequence,
        } = slot
        else {
            return (apply(el, first), false);
        };

        if *stored_hash != trigger_hash {
            *stored_hash = trigger_hash;
            *has_triggered = true;
            *sequence = build_seq(true);
        }

        if reduce_motion {
            let rest = if *has_triggered {
                let _ = sequence.sample_at(now, true);
                *phases.last().unwrap_or(&first)
            } else {
                first
            };
            return (apply(el, rest), false);
        }

        let sampled = sequence.sample_at(now, false);
        let active = sequence.is_animating();
        (apply(el, T::from_channels(&sampled)), active)
    }

    fn apply_static(self: Box<Self>, el: E) -> E {
        let Some(&val) = (if self.play_on_appear {
            self.phases.last()
        } else {
            self.phases.first()
        }) else {
            return el;
        };
        (self.apply)(el, val)
    }
}

type StyledStepFn<E> =
    fn(E, StyledTrack, &mut ElementAnimState, TrackKey, u64, Instant, bool) -> (E, bool);
type StyledStaticFn<E> = fn(E, StyledTrack) -> E;

/// Element track entry: inline zero-box [`StyledTrack`] (when `E: Styled`) or
/// boxed [`CustomTrack`] for custom closures.
enum TrackOp<E> {
    Styled(StyledTrack, StyledStepFn<E>, StyledStaticFn<E>),
    Custom(Box<dyn CustomTrack<E>>),
}

impl<E> TrackOp<E> {
    fn from_styled(track: StyledTrack) -> Self
    where
        E: Styled,
    {
        Self::Styled(
            track,
            |el, tr, state, key, frame_gen, now, rm| {
                tr.step_and_apply(el, state, key, frame_gen, now, rm)
            },
            |el, tr| tr.apply_static(el),
        )
    }

    fn kind(&self) -> TrackKind {
        match self {
            Self::Styled(tr, _, _) => tr.kind(),
            Self::Custom(tr) => tr.kind(),
        }
    }

    fn value_type_id(&self) -> TypeId {
        match self {
            Self::Styled(tr, _, _) => tr.value_type_id(),
            Self::Custom(tr) => tr.value_type_id(),
        }
    }

    fn step_and_apply(
        self,
        el: E,
        state: &mut ElementAnimState,
        key: TrackKey,
        frame_gen: u64,
        now: Instant,
        reduce_motion: bool,
    ) -> (E, bool) {
        match self {
            Self::Styled(tr, step_fn, _) => step_fn(el, tr, state, key, frame_gen, now, reduce_motion),
            Self::Custom(tr) => tr.step_and_apply(el, state, key, frame_gen, now, reduce_motion),
        }
    }

    fn apply_static(self, el: E) -> E {
        match self {
            Self::Styled(tr, _, static_fn) => static_fn(el, tr),
            Self::Custom(tr) => tr.apply_static(el),
        }
    }
}

impl Animatable for [f32; MAX_ANIM_CHANNELS] {
    const CHANNELS: usize = MAX_ANIM_CHANNELS;

    #[inline]
    fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
        for i in 0..MAX_ANIM_CHANNELS {
            out[i] = sanitize_finite(self[i], 0.0);
        }
    }

    #[inline]
    fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
        let mut out = [0.0_f32; MAX_ANIM_CHANNELS];
        for i in 0..MAX_ANIM_CHANNELS {
            out[i] = sanitize_finite(channels[i], 0.0);
        }
        out
    }
}

/// Composable GPUI element wrapper applying one or more SwiftUI-style animated
/// modifiers directly onto `E` with zero extra wrapper `Div`s.
pub struct AnimatedElement<E> {
    id: ElementId,
    element: Option<E>,
    default_motion: Motion,
    tracks: SmallVec<[TrackOp<E>; 4]>,
}

impl<E: IntoElement + 'static> AnimatedElement<E> {
    fn new(id: impl Into<ElementId>, element: E, default_motion: Motion) -> Self {
        Self {
            id: id.into(),
            element: Some(element),
            default_motion,
            tracks: SmallVec::new(),
        }
    }

    fn push_op(&mut self, op: TrackOp<E>) {
        if self.tracks.len() < MAX_TRACKS_PER_ELEMENT {
            self.tracks.push(op);
        } else if let Some(el) = self.element.take() {
            // Apply overflow tracks statically so styles are never silently dropped.
            self.element = Some(op.apply_static(el));
        }
    }

    /// Switches the [`Motion`] used for subsequent chained modifiers on this element.
    pub fn motion(mut self, motion: Motion) -> Self {
        self.default_motion = motion;
        self
    }

    /// Applies an arbitrary transformation to the wrapped inner element.
    pub fn map_element(mut self, f: impl FnOnce(E) -> E) -> Self {
        self.element = self.element.map(f);
        self
    }

    /// Conditionally applies chained animation modifiers when `condition` is `true`.
    pub fn when_animated(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }

    /// Animates any [`Animatable`] `target` value whenever it changes between renders.
    pub fn value<T: Animatable>(
        mut self,
        target: T,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        let motion = self.default_motion;
        self.push_op(TrackOp::Custom(Box::new(ValueTrack {
            initial: None,
            target,
            motion,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }

    /// Animates from `initial` to `target` on first mount, then tracks future `target` changes.
    pub fn value_from<T: Animatable>(
        mut self,
        initial: T,
        target: T,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        let motion = self.default_motion;
        self.push_op(TrackOp::Custom(Box::new(ValueTrack {
            initial: Some(initial),
            target,
            motion,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }

    /// Plays `timeline` whenever `trigger` changes (or immediately if `timeline.is_repeating()`).
    pub fn keyframes<T: Animatable, H: Hash + 'static>(
        mut self,
        trigger: H,
        timeline: KeyframeTimeline<T>,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        self.push_op(TrackOp::Custom(Box::new(KeyframeTrack {
            trigger_hash: Some(hash_trigger(&trigger)),
            play_on_appear: false,
            timeline,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }

    /// Plays `timeline` immediately on first mount.
    pub fn keyframes_on_appear<T: Animatable>(
        mut self,
        timeline: KeyframeTimeline<T>,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        self.push_op(TrackOp::Custom(Box::new(KeyframeTrack {
            trigger_hash: None,
            play_on_appear: true,
            timeline,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }

    /// Steps through `phases` whenever `trigger` changes (SwiftUI `PhaseAnimator`).
    pub fn phases<T: Animatable, H: Hash + 'static>(
        mut self,
        trigger: H,
        phases: impl IntoIterator<Item = T>,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        let motion = self.default_motion;
        self.push_op(TrackOp::Custom(Box::new(PhasesTrack {
            trigger_hash: Some(hash_trigger(&trigger)),
            play_on_appear: false,
            phases: phases.into_iter().take(MAX_PHASE_COUNT).collect(),
            motion,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }

    /// Steps through `phases` immediately on first mount.
    pub fn phases_on_appear<T: Animatable>(
        mut self,
        phases: impl IntoIterator<Item = T>,
        apply: impl FnOnce(E, T) -> E + 'static,
    ) -> Self {
        let motion = self.default_motion;
        self.push_op(TrackOp::Custom(Box::new(PhasesTrack {
            trigger_hash: None,
            play_on_appear: true,
            phases: phases.into_iter().take(MAX_PHASE_COUNT).collect(),
            motion,
            apply,
            _marker: std::marker::PhantomData,
        })));
        self
    }
}

impl<E: Styled + IntoElement + 'static> AnimatedElement<E> {
    fn push_styled(mut self, track: StyledTrack) -> Self {
        self.push_op(TrackOp::from_styled(track));
        self
    }

    pub fn opacity(self, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Opacity {
            initial: None,
            target,
            motion,
        })
    }

    pub fn opacity_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Opacity {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn offset(self, target: (f32, f32)) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Offset {
            initial: None,
            target,
            motion,
        })
    }

    pub fn offset_from(self, initial: (f32, f32), target: (f32, f32)) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Offset {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn offset_x(self, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::OffsetX {
            initial: None,
            target,
            motion,
        })
    }

    pub fn offset_x_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::OffsetX {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn offset_y(self, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::OffsetY {
            initial: None,
            target,
            motion,
        })
    }

    pub fn offset_y_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::OffsetY {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn width(self, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Width {
            initial: None,
            target,
            motion,
        })
    }

    pub fn width_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Width {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn height(self, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Height {
            initial: None,
            target,
            motion,
        })
    }

    pub fn height_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Height {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn size(self, target: (f32, f32)) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Size {
            initial: None,
            target,
            motion,
        })
    }

    pub fn size_from(self, initial: (f32, f32), target: (f32, f32)) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Size {
            initial: Some(initial),
            target,
            motion,
        })
    }

    pub fn bg(self, color: impl Into<AnimColor>) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Bg {
            initial: None,
            target: color.into(),
            motion,
        })
    }

    pub fn bg_from(self, initial: impl Into<AnimColor>, target: impl Into<AnimColor>) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Bg {
            initial: Some(initial.into()),
            target: target.into(),
            motion,
        })
    }

    pub fn border_color(self, color: impl Into<AnimColor>) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::BorderColor {
            initial: None,
            target: color.into(),
            motion,
        })
    }

    pub fn border_color_from(
        self,
        initial: impl Into<AnimColor>,
        target: impl Into<AnimColor>,
    ) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::BorderColor {
            initial: Some(initial.into()),
            target: target.into(),
            motion,
        })
    }

    pub fn rounded(self, radius: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Rounded {
            initial: None,
            target: radius,
            motion,
        })
    }

    pub fn rounded_from(self, initial: f32, target: f32) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Rounded {
            initial: Some(initial),
            target,
            motion,
        })
    }

    /// Applies `transition` smoothly whenever `visible` toggles between renders.
    ///
    /// Note: apply `.transition(...)` after `.opacity(...)` when combining both
    /// so opacity multiplies cleanly into the transition fade.
    pub fn transition(self, visible: bool, transition: Transition) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Transition {
            visible,
            appear_from_hidden: false,
            transition,
            motion,
        })
    }

    /// Runs `transition` from hidden (`0.0`) to presented (`1.0`) on first mount.
    pub fn appear_transition(self, transition: Transition) -> Self {
        let motion = self.default_motion;
        self.push_styled(StyledTrack::Transition {
            visible: true,
            appear_from_hidden: true,
            transition,
            motion,
        })
    }
}

impl<E: ParentElement> ParentElement for AnimatedElement<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(el) = &mut self.element {
            el.extend(elements);
        }
    }
}

impl<E: IntoElement + 'static> Element for AnimatedElement<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let Some(mut el) = self.element.take() else {
            let mut empty = gpui::Empty.into_any_element();
            return (empty.request_layout(window, cx), empty);
        };
        let tracks = std::mem::take(&mut self.tracks);

        let Some(global_id) = global_id else {
            for track in tracks {
                el = track.apply_static(el);
            }
            let mut any = el.into_any_element();
            return (any.request_layout(window, cx), any);
        };

        window.with_element_state(global_id, |state, window| {
            let now = cx.background_executor().now();
            let reduce_motion = cx.reduce_motion();
            let mut state = state.unwrap_or_else(ElementAnimState::new);
            let (next_el, any_active) = step_tracks(el, tracks, &mut state, now, reduce_motion);

            if any_active && !reduce_motion {
                window.request_animation_frame();
            }

            let mut any = next_el.into_any_element();
            ((any.request_layout(window, cx), any), state)
        })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// Pure frame-stepping core shared by `Element::request_layout` and unit tests.
fn step_tracks<E>(
    mut el: E,
    tracks: SmallVec<[TrackOp<E>; 4]>,
    state: &mut ElementAnimState,
    now: Instant,
    reduce_motion: bool,
) -> (E, bool) {
    let frame_gen = state.begin_frame();
    let mut any_active = false;
    let mut seen_kinds: SmallVec<[(TrackKind, TypeId, u16); 4]> = SmallVec::new();

    for track in tracks {
        let kind = track.kind();
        let type_id = track.value_type_id();
        let occurrence = if let Some((_, _, count)) = seen_kinds
            .iter_mut()
            .find(|(k, t, _)| *k == kind && *t == type_id)
        {
            let prev = *count;
            *count = count.saturating_add(1);
            prev
        } else {
            seen_kinds.push((kind, type_id, 1));
            0
        };
        let key = TrackKey {
            kind,
            occurrence,
            type_id,
        };
        let (next_el, active) = track.step_and_apply(el, state, key, frame_gen, now, reduce_motion);
        el = next_el;
        any_active |= active;
    }

    state.prune_unseen(frame_gen);
    (el, any_active)
}

/// SwiftUI-inspired declarative animation extension methods for all GPUI elements.
///
/// Use `.animated(id, motion)` to chain multiple animated properties under a
/// single [`ElementId`], or use direct one-liners like `.animate_opacity(...)`,
/// `.animate_offset(...)`, and `.with_transition(...)`.
pub trait RenkuAnimateExt: IntoElement + Sized + 'static {
    /// Opens a fluent SwiftUI-style animation modifier chain under `id`.
    fn animated(self, id: impl Into<ElementId>, motion: Motion) -> AnimatedElement<Self> {
        AnimatedElement::new(id, self, motion)
    }

    /// Implicitly animates `target` whenever it changes between renders
    /// (mirroring SwiftUI `.animation(motion, value: target)`).
    fn animate<T: Animatable>(
        self,
        id: impl Into<ElementId>,
        target: T,
        motion: Motion,
        apply: impl FnOnce(Self, T) -> Self + 'static,
    ) -> AnimatedElement<Self> {
        self.animated(id, motion).value(target, apply)
    }

    /// Animates from `initial` to `target` on first mount, then tracks future changes.
    fn animate_from<T: Animatable>(
        self,
        id: impl Into<ElementId>,
        initial: T,
        target: T,
        motion: Motion,
        apply: impl FnOnce(Self, T) -> Self + 'static,
    ) -> AnimatedElement<Self> {
        self.animated(id, motion).value_from(initial, target, apply)
    }

    /// Plays `timeline` whenever `trigger` changes (or on mount if repeating).
    fn with_keyframes<T: Animatable, H: Hash + 'static>(
        self,
        id: impl Into<ElementId>,
        trigger: H,
        timeline: KeyframeTimeline<T>,
        apply: impl FnOnce(Self, T) -> Self + 'static,
    ) -> AnimatedElement<Self> {
        self.animated(id, Motion::instant())
            .keyframes(trigger, timeline, apply)
    }

    /// Steps through `phases` with `motion` whenever `trigger` changes.
    fn with_phases<T: Animatable, H: Hash + 'static>(
        self,
        id: impl Into<ElementId>,
        trigger: H,
        phases: impl IntoIterator<Item = T>,
        motion: Motion,
        apply: impl FnOnce(Self, T) -> Self + 'static,
    ) -> AnimatedElement<Self> {
        self.animated(id, motion).phases(trigger, phases, apply)
    }

    fn animate_opacity(
        self,
        id: impl Into<ElementId>,
        opacity: f32,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).opacity(opacity)
    }

    fn animate_offset(
        self,
        id: impl Into<ElementId>,
        offset: (f32, f32),
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).offset(offset)
    }

    fn animate_width(
        self,
        id: impl Into<ElementId>,
        width: f32,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).width(width)
    }

    fn animate_height(
        self,
        id: impl Into<ElementId>,
        height: f32,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).height(height)
    }

    fn animate_size(
        self,
        id: impl Into<ElementId>,
        size: (f32, f32),
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).size(size)
    }

    fn animate_bg(
        self,
        id: impl Into<ElementId>,
        color: impl Into<AnimColor>,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).bg(color)
    }

    fn animate_border_color(
        self,
        id: impl Into<ElementId>,
        color: impl Into<AnimColor>,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).border_color(color)
    }

    fn animate_rounded(
        self,
        id: impl Into<ElementId>,
        radius: f32,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).rounded(radius)
    }

    /// Applies `transition` smoothly whenever `visible` changes.
    fn with_transition(
        self,
        id: impl Into<ElementId>,
        visible: bool,
        transition: Transition,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).transition(visible, transition)
    }

    /// Plays `transition` from hidden to presented when the element first mounts.
    fn with_appear_transition(
        self,
        id: impl Into<ElementId>,
        transition: Transition,
        motion: Motion,
    ) -> AnimatedElement<Self>
    where
        Self: Styled,
    {
        self.animated(id, motion).appear_transition(transition)
    }
}

impl<E: IntoElement + 'static> RenkuAnimateExt for E {}

fn hash_trigger<H: Hash + 'static>(trigger: &H) -> u64 {
    let mut hasher = DefaultHasher::new();
    TypeId::of::<H>().hash(&mut hasher);
    trigger.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::curve::{Curve, ms};
    use gpui::{AbsoluteLength, DefiniteLength, Length, div};

    fn run_frame(
        mut animated: AnimatedElement<gpui::Div>,
        state: &mut ElementAnimState,
        now: Instant,
        reduce_motion: bool,
    ) -> (gpui::Div, bool) {
        let el = animated.element.take().unwrap();
        let tracks = std::mem::take(&mut animated.tracks);
        step_tracks(el, tracks, state, now, reduce_motion)
    }

    #[test]
    fn repeating_element_tracks_advance_and_finish_without_freezing() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let motion = Motion::linear(ms(100)).repeat_count(2, true);

        let (mut d0, a0) = run_frame(
            div().animated("p", motion).opacity_from(0.2, 1.0),
            &mut state,
            t0,
            false,
        );
        assert!(a0);
        assert!((d0.style().opacity.unwrap() - 0.2).abs() < 1e-3);

        let (mut d1, a1) = run_frame(
            div().animated("p", motion).opacity_from(0.2, 1.0),
            &mut state,
            t0 + ms(50),
            false,
        );
        assert!(a1);
        assert!((d1.style().opacity.unwrap() - 0.6).abs() < 1e-2);

        let (mut d2, a2) = run_frame(
            div().animated("p", motion).opacity_from(0.2, 1.0),
            &mut state,
            t0 + ms(200),
            false,
        );
        assert!(!a2, "2-cycle repeat_count must settle instead of spinning RAF");
        assert!((d2.style().opacity.unwrap() - 0.2).abs() < 1e-2);

        // Post-settlement unrelated re-renders must NOT re-trigger the completed animation!
        let (mut d3, a3) = run_frame(
            div().animated("p", motion).opacity_from(0.2, 1.0),
            &mut state,
            t0 + ms(216),
            false,
        );
        assert!(!a3, "post-settlement render must not re-trigger repeat_count(2, true)");
        assert!((d3.style().opacity.unwrap() - 0.2).abs() < 1e-2);

        let (mut d4, a4) = run_frame(
            div().animated("p", motion).opacity_from(0.2, 1.0),
            &mut state,
            t0 + ms(232),
            false,
        );
        assert!(!a4);
        assert!((d4.style().opacity.unwrap() - 0.2).abs() < 1e-2);
    }

    #[test]
    fn nan_cubic_bezier_on_element_does_not_reset_or_spin_infinitely() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let m = Motion::cubic_bezier(f32::NAN, f32::NAN, f32::INFINITY, 0.5, ms(100));

        let (_, a0) = run_frame(div().animated("b", m).opacity_from(0.0, 1.0), &mut state, t0, false);
        assert!(a0);
        let (_, a1) = run_frame(
            div().animated("b", m).opacity_from(0.0, 1.0),
            &mut state,
            t0 + ms(100),
            false,
        );
        assert!(!a1, "NaN cubic bezier must settle cleanly");
    }

    #[test]
    fn conditional_track_pruning_replays_appear_animation_on_reentry() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let m = Motion::linear(ms(100));

        // Mount & settle
        let _ = run_frame(
            div().animated("c", m).when_animated(true, |a| a.opacity_from(0.0, 1.0)),
            &mut state,
            t0,
            false,
        );
        let (mut settled, active) = run_frame(
            div().animated("c", m).when_animated(true, |a| a.opacity_from(0.0, 1.0)),
            &mut state,
            t0 + ms(100),
            false,
        );
        assert!(!active);
        assert!((settled.style().opacity.unwrap() - 1.0).abs() < 1e-3);

        // Remove conditional track -> pruned from ElementAnimState
        let _ = run_frame(
            div().animated("c", m).when_animated(false, |a| a.opacity_from(0.0, 1.0)),
            &mut state,
            t0 + ms(150),
            false,
        );
        assert!(state.entries.is_empty());

        // Re-insert -> replays cleanly from 0.0!
        let (mut reentered, active2) = run_frame(
            div().animated("c", m).when_animated(true, |a| a.opacity_from(0.0, 1.0)),
            &mut state,
            t0 + ms(200),
            false,
        );
        assert!(active2);
        assert!((reentered.style().opacity.unwrap() - 0.0).abs() < 1e-3);
    }

    #[test]
    fn untriggered_keyframes_and_phases_respect_reduce_motion_and_repeating_resumes() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let exit_tl = KeyframeTimeline::new(0.0_f32).then(-340.0, ms(200), Curve::Linear);

        // Untriggered keyframe under reduce_motion stays at start_value (0.0), NOT -340.0!
        let (mut d0, a0) = run_frame(
            div().with_keyframes("k", false, exit_tl.clone(), |el, x| el.left(px(x))),
            &mut state,
            t0,
            true,
        );
        assert!(!a0);
        assert_eq!(
            d0.style().inset.left,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(0.0))
            )))
        );

        // Trigger flips to true under reduce_motion -> snaps to end_value (-340.0)
        let (mut d1, a1) = run_frame(
            div().with_keyframes("k", true, exit_tl, |el, x| el.left(px(x))),
            &mut state,
            t0 + ms(16),
            true,
        );
        assert!(!a1);
        assert_eq!(
            d1.style().inset.left,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(-340.0))
            )))
        );

        // Repeating keyframe resumes when reduce_motion toggles OFF
        let mut rep_state = ElementAnimState::new();
        let rep_tl = KeyframeTimeline::new(0.0_f32)
            .then(10.0, ms(100), Curve::Linear)
            .repeat(true);
        let (_, a_rm) = run_frame(
            div().with_keyframes("r", 0u32, rep_tl.clone(), |el, x| el.left(px(x))),
            &mut rep_state,
            t0,
            true,
        );
        assert!(!a_rm);
        let (_, a_resumed) = run_frame(
            div().with_keyframes("r", 0u32, rep_tl, |el, x| el.left(px(x))),
            &mut rep_state,
            t0 + ms(50),
            false,
        );
        assert!(a_resumed, "repeating keyframe must resume when reduce_motion turns off");

        // Untriggered phases under reduce_motion stay at phase 0 (0.0), NOT 1.0!
        let mut ph_state = ElementAnimState::new();
        let (mut p0, pa0) = run_frame(
            div().with_phases("ph", 0u32, [0.0_f32, 1.0], Motion::linear(ms(100)), |el, a| {
                el.opacity(a)
            }),
            &mut ph_state,
            t0,
            true,
        );
        assert!(!pa0);
        assert_eq!(p0.style().opacity, Some(0.0));

        // Trigger while reduce_motion is ON -> snaps to 1.0 and settles so toggling
        // reduce_motion OFF later does NOT retroactively replay from 0.0
        let (mut p1, pa1) = run_frame(
            div().with_phases("ph", 1u32, [0.0_f32, 1.0], Motion::linear(ms(100)), |el, a| {
                el.opacity(a)
            }),
            &mut ph_state,
            t0 + ms(16),
            true,
        );
        assert!(!pa1);
        assert_eq!(p1.style().opacity, Some(1.0));

        let (mut p2, pa2) = run_frame(
            div().with_phases("ph", 1u32, [0.0_f32, 1.0], Motion::linear(ms(100)), |el, a| {
                el.opacity(a)
            }),
            &mut ph_state,
            t0 + ms(32),
            false,
        );
        assert!(!pa2, "already-snapped phases must not replay after reduce_motion turns off");
        assert_eq!(p2.style().opacity, Some(1.0));
    }

    #[test]
    fn asymmetric_transition_midflight_toggle_reverses_without_teleporting() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let slide = Transition::slide(200.0);
        let m = Motion::linear(ms(200));

        // Mount hidden at progress 0.0
        let _ = run_frame(
            div().with_transition("s", false, slide.clone(), m),
            &mut state,
            t0,
            false,
        );
        // Toggle visible = true -> inserting from Leading (-200 -> 0)
        let _ = run_frame(
            div().with_transition("s", true, slide.clone(), m),
            &mut state,
            t0 + ms(10),
            false,
        );
        let (mut mid, _) = run_frame(
            div().with_transition("s", true, slide.clone(), m),
            &mut state,
            t0 + ms(110),
            false,
        );
        let mid_x = match mid.style().inset.left {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))) => p.as_f32(),
            other => panic!("expected px left inset, got {other:?}"),
        };
        assert!(mid_x < -80.0 && mid_x > -120.0, "mid_x={mid_x}");

        // Rapidly toggle visible = false mid-flight -> stays on Leading side (negative X),
        // never teleports to +100px!
        let (mut rev, _) = run_frame(
            div().with_transition("s", false, slide, m),
            &mut state,
            t0 + ms(120),
            false,
        );
        let rev_x = match rev.style().inset.left {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))) => p.as_f32(),
            other => panic!("expected px left inset, got {other:?}"),
        };
        assert!(
            rev_x < 0.0,
            "mid-flight reversal should remain on Leading side, got {rev_x}"
        );
    }

    #[derive(Clone, Copy, PartialEq)]
    struct BadChannelCount(f32);

    impl Animatable for BadChannelCount {
        const CHANNELS: usize = 0;

        fn to_channels(&self, out: &mut [f32; MAX_ANIM_CHANNELS]) {
            out[0] = self.0;
        }

        fn from_channels(channels: &[f32; MAX_ANIM_CHANNELS]) -> Self {
            Self(channels[0])
        }
    }

    #[test]
    fn custom_animatable_with_zero_channels_does_not_reset_or_spin_infinitely() {
        let mut state = ElementAnimState::new();
        let t0 = Instant::now();
        let m = Motion::linear(ms(100));

        let (_, a0) = run_frame(
            div().animate_from("z", BadChannelCount(0.0), BadChannelCount(1.0), m, |el, v| {
                el.opacity(v.0)
            }),
            &mut state,
            t0,
            false,
        );
        assert!(a0);
        let (_, a1) = run_frame(
            div().animate_from("z", BadChannelCount(0.0), BadChannelCount(1.0), m, |el, v| {
                el.opacity(v.0)
            }),
            &mut state,
            t0 + ms(100),
            false,
        );
        assert!(!a1, "CHANNELS == 0 custom Animatable must settle cleanly");
    }
}

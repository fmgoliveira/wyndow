use super::*;
use crate::gesture::Gesture;
use crate::gesture::synthetic::{TUNING, frame, swipe};

const ALL: Setup = Setup {
    workspace: Some(3),
    scroll: Some(3),
    overview: Some(4),
};

fn run(setup: Setup, frames: impl IntoIterator<Item = Frame>) -> Vec<Swipe> {
    let mut recogniser = Recogniser::new(setup);
    frames
        .into_iter()
        .filter_map(|f| recogniser.push(&f, &TUNING))
        .collect()
}

fn ends(swipes: &[Swipe]) -> (Gesture, f32, f32) {
    let Some(&Swipe::Begin { gesture, .. }) = swipes.first() else {
        panic!("no beginning: {swipes:?}");
    };
    let Some(&Swipe::End { progress, speed }) = swipes.last() else {
        panic!("no end: {swipes:?}");
    };
    (gesture, progress, speed)
}

#[test]
fn each_gesture_in_each_direction() {
    for (fingers, dx, dy, expected) in [
        (3, 0, -10, Gesture::Workspace),
        (3, 0, 10, Gesture::Workspace),
        (3, -10, 0, Gesture::Scroll),
        (3, 10, 0, Gesture::Scroll),
        (4, 0, -10, Gesture::Overview),
    ] {
        let (gesture, progress, speed) = ends(&run(ALL, swipe(fingers, dx, dy, 30)));
        assert_eq!(gesture, expected);
        let sign = (dx + dy).signum() as f32;
        assert_eq!(progress.signum(), sign);
        assert_eq!(speed.signum(), sign);
    }
}

#[test]
fn progress_is_travel_in_steps_from_where_the_axis_was_chosen() {
    // A step is 25 % of 800 = 200 units; the axis locks at 24, after 3 frames.
    let (_, progress, speed) = ends(&run(ALL, swipe(3, 0, -10, 23)));
    assert!((progress + 1.0).abs() < 1e-5, "{progress}");
    // 72 ms of movement and the 8 ms to the lift: 0.45 steps in 80 ms.
    assert!((speed + 5.625).abs() < 0.01, "{speed}");
}

#[test]
fn letting_go_after_resting_has_no_speed() {
    let mut frames: Vec<Frame> = swipe(3, 0, -10, 20).collect();
    let lift = frames.pop().unwrap();
    for i in 21..60 {
        frames.push(frame(3, i, 0, -200));
    }
    frames.push(lift);
    let (_, progress, speed) = ends(&run(ALL, frames));
    assert!(progress < -0.8);
    assert_eq!(speed, 0.0);
}

#[test]
fn a_hold_the_pad_does_not_report_is_not_a_flick() {
    // Drag, hold still for 200 ms with no reports, lift.
    let mut frames: Vec<Frame> = swipe(3, 0, -10, 8).collect();
    frames.pop();
    frames.push(Frame::new(8 * 80 + 2000));
    let (_, progress, speed) = ends(&run(ALL, frames));
    assert_eq!(speed, 0.0);
    assert!(!finishes(progress, speed, 0.35, 1.0), "{progress}");
}

#[test]
fn one_two_and_five_fingers_are_nothing() {
    for fingers in [1, 2, 5] {
        assert_eq!(run(ALL, swipe(fingers, 0, -10, 30)), []);
    }
}

#[test]
fn a_tap_and_a_rest_are_nothing() {
    assert_eq!(run(ALL, swipe(3, 0, 0, 30)), []);
    assert_eq!(run(ALL, swipe(3, 0, -1, 10)), []);
}

#[test]
fn a_gesture_turned_off_is_not_read() {
    let setup = Setup {
        scroll: None,
        ..ALL
    };
    assert_eq!(run(setup, swipe(3, 10, 0, 30)), []);
    assert_eq!(run(Setup::default(), swipe(3, 0, -10, 30)), []);
}

#[test]
fn the_axis_is_chosen_once() {
    let mut frames: Vec<Frame> = (0..10).map(|i| frame(3, i, 0, -10 * i as i32)).collect();
    frames.extend((10..50).map(|i| frame(3, i, 20 * (i as i32 - 10), -90)));
    frames.push(Frame::new(50 * 80));
    assert_eq!(ends(&run(ALL, frames)).0, Gesture::Workspace);
}

#[test]
fn a_finger_added_during_it_changes_nothing() {
    let mut frames: Vec<Frame> = (0..10).map(|i| frame(3, i, 0, -10 * i as i32)).collect();
    frames.extend((10..30).map(|i| frame(4, i, 0, -10 * i as i32)));
    frames.push(Frame::new(30 * 80));
    let swipes = run(ALL, frames);
    assert_eq!(ends(&swipes).0, Gesture::Workspace);
    assert!((ends(&swipes).1 + 1.3).abs() < 1e-5);
}

#[test]
fn a_finger_lifted_is_letting_go_and_the_rest_are_ignored() {
    let mut frames: Vec<Frame> = (0..20).map(|i| frame(3, i, 0, -10 * i as i32)).collect();
    frames.extend((20..40).map(|i| frame(2, i, 0, -10 * i as i32)));
    // Back to three without lifting all: not a new swipe.
    frames.extend((40..60).map(|i| frame(3, i, 0, -10 * i as i32)));
    let swipes = run(ALL, frames);
    let ended = swipes
        .iter()
        .filter(|s| matches!(s, Swipe::End { .. }))
        .count();
    let begun = swipes
        .iter()
        .filter(|s| matches!(s, Swipe::Begin { .. }))
        .count();
    assert_eq!((begun, ended), (1, 1));
}

#[test]
fn fingers_landing_one_by_one() {
    let mut frames = vec![frame(1, 0, 0, 0), frame(2, 1, 0, 0), frame(3, 2, 0, 0)];
    frames.extend(swipe(4, 0, -10, 20));
    assert_eq!(ends(&run(ALL, frames)).0, Gesture::Overview);
}

#[test]
fn going_back_past_the_start_turns() {
    let mut frames: Vec<Frame> = (0..20).map(|i| frame(3, i, 0, -10 * i as i32)).collect();
    frames.extend((0..40).map(|i| frame(3, 20 + i, 0, -190 + 10 * i as i32)));
    let turns = run(ALL, frames)
        .iter()
        .filter(|s| matches!(s, Swipe::Move { turned: true, .. }))
        .count();
    assert_eq!(turns, 1);
}

#[test]
fn silence_loses_a_swipe_that_is_under_way() {
    let mut recogniser = Recogniser::new(ALL);
    for f in (0..10).map(|i| frame(3, i, 0, -10 * i as i32)) {
        recogniser.push(&f, &TUNING);
    }
    assert!(recogniser.driving());
    assert_eq!(recogniser.lost(), Some(Swipe::Lost));
    assert!(!recogniser.busy());
    assert_eq!(recogniser.lost(), None);
}

#[test]
fn the_scan_time_may_wrap() {
    let frames = (0..20).map(|i| {
        let mut f = frame(3, i, 0, -10 * i as i32);
        f.scan_time = (65_500 + i * 80) & 0xFFFF;
        f
    });
    let lift = std::iter::once(Frame::new((65_500 + 20 * 80) & 0xFFFF));
    let (_, _, speed) = ends(&run(ALL, frames.chain(lift)));
    assert!((speed + 5.625).abs() < 0.01, "{speed}");
}

#[test]
fn far_or_fast_goes_through() {
    let finishes = |progress, speed| finishes(progress, speed, 0.35, 1.0);
    // Slow and long, fast and short.
    assert!(finishes(-0.5, 0.0));
    assert!(finishes(-0.1, -2.0));
    // Slow and short.
    assert!(!finishes(-0.2, -0.5));
    // Flicked back.
    assert!(!finishes(-0.8, 2.0));
    assert!(!finishes(0.0, 3.0));
}

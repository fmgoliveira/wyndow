//! The recogniser on real frames: sixteen swipes recorded on the owner's
//! laptop (T51). Apart, with its fixture, so that both can be dropped.

use wyndow_core::gesture::{Contact, Frame, Gesture, Recogniser, Setup, Swipe, Tuning, finishes};

const RECORDING: &str = include_str!("fixtures/touchpad-recording.txt");

/// The recorded touchpad's logical size, from its preparsed data, and the
/// `gesture.*` tokens.
const TUNING: Tuning = Tuning {
    width: 1584,
    height: 924,
    lock: 0.03,
    step: 0.25,
    speed_window: 0.08,
};
const COMMIT: f32 = 0.35;
const FLICK: f32 = 1.0;

/// Each `# swipe <n> <fingers> <direction>` with its `f` lines:
/// `f <scan time> <id>,<x>,<y>,<tip>,<confidence> ...`.
fn swipes() -> Vec<(usize, &'static str, Vec<Frame>)> {
    let mut swipes: Vec<(usize, &str, Vec<Frame>)> = Vec::new();
    for line in RECORDING.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("#") => {
                let fingers = words.nth(2).and_then(|w| w.parse().ok()).unwrap();
                swipes.push((fingers, words.next().unwrap(), Vec::new()));
            }
            Some("f") => {
                let mut frame = Frame::new(words.next().unwrap().parse().unwrap());
                for contact in words {
                    let n: Vec<i32> = contact.split(',').map(|v| v.parse().unwrap()).collect();
                    frame.push(Contact {
                        id: n[0] as u32,
                        x: n[1],
                        y: n[2],
                        tip: n[3] != 0,
                        confidence: n[4] != 0,
                    });
                }
                swipes.last_mut().unwrap().2.push(frame);
            }
            _ => {}
        }
    }
    swipes
}

fn setup() -> Setup {
    Setup {
        workspace: Some(3),
        scroll: Some(3),
        overview: Some(4),
    }
}

#[test]
fn every_recorded_swipe_is_found_and_goes_through() {
    let swipes = swipes();
    assert_eq!(swipes.len(), 16);
    for (number, (fingers, direction, frames)) in swipes.iter().enumerate() {
        let what = format!("swipe {}: {fingers} {direction}", number + 1);
        let gesture = match (*fingers, *direction) {
            (4, _) => Gesture::Overview,
            (_, "Up" | "Down") => Gesture::Workspace,
            _ => Gesture::Scroll,
        };
        let sign = if matches!(*direction, "Up" | "Left") {
            -1.0
        } else {
            1.0
        };
        let mut recogniser = Recogniser::new(setup());
        let found: Vec<Swipe> = frames
            .iter()
            .filter_map(|frame| recogniser.push(frame, &TUNING))
            .filter(|swipe| !matches!(swipe, Swipe::Move { turned: false, .. }))
            .collect();
        let [
            Swipe::Begin {
                gesture: began,
                progress: begun,
            },
            Swipe::End { progress, speed },
        ] = found[..]
        else {
            panic!("{what}: {found:?}");
        };
        assert_eq!(began, gesture, "{what}");
        assert_eq!(begun.signum(), sign, "{what}");
        assert_eq!(progress.signum(), sign, "{what}");
        assert!(
            finishes(progress, speed, COMMIT, FLICK),
            "{what}: {progress} at {speed}"
        );
    }
}

/// The same frames with a third finger never down: pointer moves, two-finger
/// scrolls and resting fingers.
#[test]
fn fewer_than_three_fingers_is_never_a_swipe() {
    for (_, _, frames) in swipes() {
        let mut recogniser = Recogniser::new(setup());
        for frame in frames.iter().filter(|f| f.fingers().count() < 3) {
            assert_eq!(recogniser.push(frame, &TUNING), None);
        }
    }
}

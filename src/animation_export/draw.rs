//! Draws the frames of a timeline on several threads and hands them on in order.
use std::{
    collections::BTreeMap,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use super::{AnimationOptions, AnimationPlan};
use crate::{Document, timeline::captions::CaptionOverlay};

/// Highest number of threads that draw frames.
pub const RENDER_MAX_JOBS: u32 = 64;

/// Half of the processor cores, so that other programs stay usable.
pub fn default_render_jobs() -> u32 {
    let cores = thread::available_parallelism().map_or(1, usize::from) as u32;
    (cores / 2).clamp(1, 16)
}

/// A frame to draw, and the number of timeline frames that it stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) number: u32,
    pub(crate) hold: u32,
}

/// Each `step`-th frame of the range.
pub(crate) fn stepped(from: u32, to: u32, step: u32) -> Vec<Frame> {
    (from..=to)
        .step_by(step as usize)
        .map(|number| Frame {
            number,
            hold: step.min(to - number + 1),
        })
        .collect()
}

/// `count` frames that divide the range evenly, with the first and the last.
pub(crate) fn spread(from: u32, to: u32, count: u32) -> Vec<Frame> {
    let last = count.saturating_sub(1).max(1);
    (0..count)
        .map(|index| Frame {
            number: from + ((to - from) * index + last / 2) / last,
            hold: 1,
        })
        .collect()
}

struct Shared {
    next: u32,
    delivered: u32,
    ready: BTreeMap<u32, Result<Vec<u8>, String>>,
    stopped: bool,
}

/// Ends all threads when the delivery ends or when a worker panics. Without it
/// the others wait forever.
struct Stop<'a> {
    shared: &'a Mutex<Shared>,
    changed: &'a Condvar,
    only_on_panic: bool,
}

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        if !self.only_on_panic || thread::panicking() {
            lock(self.shared).stopped = true;
            self.changed.notify_all();
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

type NewPlan<'a> = fn(&Document, AnimationOptions<'a>) -> Result<AnimationPlan<'a>, String>;

/// What the frames show.
pub(crate) struct Scene<'d, 'a> {
    pub(crate) document: &'d Document,
    pub(crate) options: AnimationOptions<'a>,
    pub(crate) plan: NewPlan<'a>,
    /// The track of captions that the frames hold.
    pub(crate) captions: Option<&'d str>,
}

/// Makes the item with this number.
type DrawItem<'a, T> = dyn Fn(&mut T, u32) -> Result<Vec<u8>, String> + Sync + 'a;

/// Makes `count` items on several threads and calls `sink` with each of them in
/// order. `tools` runs one time on each thread, and `draw` gets its result. The
/// output does not depend on the number of jobs. At most two items for each job
/// are in memory.
pub(crate) fn in_order<T>(
    count: u32,
    jobs: u32,
    tools: &(dyn Fn() -> Result<T, String> + Sync),
    draw: &DrawItem<'_, T>,
    cancelled: &dyn Fn() -> Result<(), String>,
    sink: &mut dyn FnMut(u32, Vec<u8>) -> Result<(), String>,
) -> Result<(), String> {
    let jobs = jobs.clamp(1, RENDER_MAX_JOBS).min(count.max(1));
    let shared = Mutex::new(Shared {
        next: 0,
        delivered: 0,
        ready: BTreeMap::new(),
        stopped: false,
    });
    let changed = Condvar::new();
    let window = jobs * 2;
    let work = || {
        let _stop = Stop {
            shared: &shared,
            changed: &changed,
            only_on_panic: true,
        };
        let mut tools = tools();
        loop {
            let index = {
                let mut state = lock(&shared);
                while !state.stopped && state.next < count && state.next >= state.delivered + window
                {
                    state = changed.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                if state.stopped || state.next == count {
                    return;
                }
                state.next += 1;
                state.next - 1
            };
            let pixels = match &mut tools {
                Ok(tools) => draw(tools, index),
                Err(error) => Err(error.clone()),
            };
            lock(&shared).ready.insert(index, pixels);
            changed.notify_all();
        }
    };
    thread::scope(|scope| {
        // The caller's thread delivers. It stops the workers when it leaves.
        let _stop = Stop {
            shared: &shared,
            changed: &changed,
            only_on_panic: false,
        };
        for _ in 0..jobs {
            scope.spawn(work);
        }
        for index in 0..count {
            let pixels = {
                let mut state = lock(&shared);
                loop {
                    cancelled()?;
                    if let Some(pixels) = state.ready.remove(&index) {
                        break pixels?;
                    }
                    if state.stopped {
                        return Err("A frame renderer stopped unexpectedly".into());
                    }
                    state = changed
                        .wait_timeout(state, Duration::from_millis(50))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            };
            sink(index, pixels)?;
            lock(&shared).delivered = index + 1;
            changed.notify_all();
        }
        Ok(())
    })
}

/// Draws `frames` and calls `sink` with each frame and its data, in the order
/// of the list. `finish` turns the straight RGBA pixels of a frame into that
/// data on the thread that drew it.
pub(crate) fn draw_frames(
    scene: Scene<'_, '_>,
    frames: &[Frame],
    finish: &(dyn Fn(Vec<u8>) -> Result<Vec<u8>, String> + Sync),
    cancelled: &dyn Fn() -> Result<(), String>,
    sink: &mut dyn FnMut(Frame, Vec<u8>) -> Result<(), String>,
) -> Result<(), String> {
    let Scene {
        document,
        options,
        plan,
        captions,
    } = scene;
    let count = frames.len() as u32;
    in_order(
        count,
        options.jobs.unwrap_or_else(default_render_jobs),
        &|| {
            let captions = captions
                .map(|track| CaptionOverlay::new(document, options.board, track))
                .transpose()?;
            Ok((plan(document, options)?, captions))
        },
        &|(plan, captions), index| {
            let frame = frames[index as usize].number;
            let pixels = plan.frame_pixels_with_captions(document, frame, captions.as_mut())?;
            finish(pixels).map_err(|error| format!("cannot encode frame {frame}: {error}"))
        },
        cancelled,
        &mut |index, pixels| {
            sink(frames[index as usize], pixels)?;
            if let Some(progress) = options.progress {
                progress(index + 1, count);
            }
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn scene() -> Document {
        let mut doc = Document::new(40, 32).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"tile","kind":"rectangle","x":0,"y":8,"width":8,"height":8,"fill":"#dd3519"}),
            json!({"op":"set_timeline","fps":24,"frames":40}),
            json!({"op":"set_key","id":"tile","frame":0,"x":0}),
            json!({"op":"set_key","id":"tile","frame":39,"x":30}),
        ])
        .unwrap();
        doc
    }

    fn draw(document: &Document, jobs: u32, step: u32) -> Vec<(u32, Vec<u8>)> {
        let options = AnimationOptions {
            jobs: Some(jobs),
            ..Default::default()
        };
        let mut drawn = Vec::new();
        draw_frames(
            Scene {
                document,
                options,
                plan: AnimationPlan::for_movie,
                captions: None,
            },
            &stepped(3, 36, step),
            &Ok,
            &|| Ok(()),
            &mut |frame, pixels| {
                drawn.push((frame.number, pixels));
                Ok(())
            },
        )
        .unwrap();
        drawn
    }

    #[test]
    fn the_number_of_jobs_changes_neither_the_order_nor_the_pixels() {
        let document = scene();
        let one = draw(&document, 1, 1);
        assert_eq!(
            one.iter().map(|(frame, _)| *frame).collect::<Vec<_>>(),
            (3..=36).collect::<Vec<_>>()
        );
        assert!(one[0].1 != one[33].1);
        assert!(draw(&document, 7, 1) == one);
        let steps = draw(&document, 3, 10);
        assert_eq!(
            steps.iter().map(|(frame, _)| *frame).collect::<Vec<_>>(),
            [3, 13, 23, 33]
        );
        assert!(steps[1].1 == one[10].1);
    }

    #[test]
    fn a_step_keeps_the_length_and_a_spread_keeps_both_ends() {
        let holds: Vec<_> = stepped(3, 36, 10).iter().map(|frame| frame.hold).collect();
        assert_eq!(holds, [10, 10, 10, 4]);
        let numbers = |from, to, count| -> Vec<_> {
            spread(from, to, count)
                .iter()
                .map(|frame| frame.number)
                .collect()
        };
        assert_eq!(numbers(0, 119, 5), [0, 30, 60, 89, 119]);
        assert_eq!(numbers(4, 6, 3), [4, 5, 6]);
        assert_eq!(numbers(7, 90, 1), [7]);
    }

    #[test]
    fn an_error_or_a_cancellation_ends_all_workers() {
        let document = scene();
        let frames = stepped(0, 39, 1);
        let options = AnimationOptions {
            jobs: Some(4),
            ..Default::default()
        };
        let full = draw_frames(
            Scene {
                document: &document,
                options,
                plan: AnimationPlan::for_movie,
                captions: None,
            },
            &frames,
            &Ok,
            &|| Ok(()),
            &mut |frame, _| {
                if frame.number == 5 {
                    Err("disk full".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(full.unwrap_err(), "disk full");
        let stopped = draw_frames(
            Scene {
                document: &document,
                options,
                plan: AnimationPlan::for_movie,
                captions: None,
            },
            &frames,
            &Ok,
            &|| Err("cancelled".into()),
            &mut |_, _| Ok(()),
        );
        assert_eq!(stopped.unwrap_err(), "cancelled");
        let missing = AnimationOptions {
            board: Some("missing"),
            ..options
        };
        let error = draw_frames(
            Scene {
                document: &document,
                options: missing,
                plan: AnimationPlan::for_movie,
                captions: None,
            },
            &frames,
            &Ok,
            &|| Ok(()),
            &mut |_, _| Ok(()),
        );
        assert!(error.unwrap_err().contains("missing"));
    }
}

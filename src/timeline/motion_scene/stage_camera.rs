//! Whole-stage framing using the shared Video camera track and clock.
use serde_json::{Value, json};

use super::{CameraPose, Ease, Key, MotionScene, at, put_key, remove_key};
use crate::{Artboard, Document};

const DISTANCE: f64 = 100.0;
const MIN_SCALE: f64 = 0.05;
const MAX_SCALE: f64 = 20.0;

impl CameraPose {
    fn stage_scale(self) -> f64 {
        self.zoom / self.distance
    }

    fn bounds(self, board: &Artboard) -> Artboard {
        let scale = self.stage_scale();
        if scale == 1.0
            && self.x == board.x + board.width * 0.5
            && self.y == board.y + board.height * 0.5
        {
            return board.clone();
        }
        let width = board.width / scale;
        let height = board.height / scale;
        Artboard {
            x: self.x - width * 0.5,
            y: self.y - height * 0.5,
            width,
            height,
            ..board.clone()
        }
    }
}

impl MotionScene {
    pub(super) fn validate_stage_camera(&self) -> Result<(), String> {
        if !self.stage_camera {
            return Ok(());
        }
        if self.camera.is_empty()
            || self.camera.iter().any(|key| {
                key.value.distance != DISTANCE
                    || !(MIN_SCALE..=MAX_SCALE).contains(&key.value.stage_scale())
            })
        {
            return Err("whole-stage camera needs saved keys with 5 to 2000 percent zoom".into());
        }
        if self
            .layers
            .values()
            .any(|effects| !effects.depth.is_empty())
        {
            return Err(
                "whole-stage framing cannot be combined with per-layer camera depth".into(),
            );
        }
        Ok(())
    }

    pub(super) fn add_stage_camera(&mut self, board: &Artboard) -> Result<(), String> {
        if !self.camera.is_empty() {
            return Err("a camera already exists on the shared timeline".into());
        }
        self.camera.push(Key {
            frame: 0,
            value: CameraPose {
                x: board.x + board.width * 0.5,
                y: board.y + board.height * 0.5,
                zoom: DISTANCE,
                distance: DISTANCE,
            },
            interpolation: Ease::Linear,
        });
        self.stage_camera = true;
        Ok(())
    }

    pub(super) fn set_stage_camera(
        &mut self,
        frame: u32,
        x: f64,
        y: f64,
        zoom: f64,
        interpolation: Ease,
    ) -> Result<(), String> {
        if !self.stage_camera {
            return Err("add a whole-stage camera before editing its keys".into());
        }
        put_key(
            &mut self.camera,
            Key {
                frame,
                value: CameraPose {
                    x,
                    y,
                    zoom,
                    distance: DISTANCE,
                },
                interpolation,
            },
        )
    }

    pub(super) fn remove_stage_camera(&mut self, frame: Option<u32>) -> Result<(), String> {
        if !self.stage_camera {
            return Err("there is no whole-stage camera to remove".into());
        }
        if let Some(frame) = frame {
            remove_key(&mut self.camera, frame)?;
        } else {
            self.camera.clear();
        }
        self.stage_camera = !self.camera.is_empty();
        Ok(())
    }
}

impl Document {
    /// Read saved whole-stage camera keys and exact frame bounds on the global timeline.
    pub fn read_draw_camera(&self, frame: u32) -> Result<Value, String> {
        self.require_timeline()?.require_frame(frame)?;
        let boards = self.artboards();
        let board = &boards[0];
        let motion = self.motion_scene.as_deref();
        let stage = motion.filter(|scene| scene.stage_camera);
        let pose = stage.and_then(|scene| at(&scene.camera, frame));
        let bounds = pose.map_or_else(|| board.clone(), |camera| camera.bounds(board));
        let camera = pose.map(|value| json!({"x":value.x,"y":value.y,"zoom_percent":value.zoom}));
        let keys = stage.map_or_else(Vec::new, |scene| {
            scene
                .camera
                .iter()
                .map(|key| {
                    json!({"frame":key.frame,"x":key.value.x,"y":key.value.y,
                "zoom_percent":key.value.zoom,"interpolation":key.interpolation})
                })
                .collect()
        });
        let available = boards.len() == 1
            && board.width <= super::MAX_POSITION
            && board.height <= super::MAX_POSITION
            && board.width.ceil() * board.height.ceil() <= super::MOTION_MAX_PIXELS as f64
            && super::coordinate(board.x + board.width * 0.5)
            && super::coordinate(board.y + board.height * 0.5)
            && !motion.is_some_and(|scene| {
                !scene.camera.is_empty()
                    || scene
                        .layers
                        .values()
                        .any(|effects| !effects.depth.is_empty())
            });
        Ok(
            json!({"frame":frame,"available":available,"camera":camera,"keys":keys,
            "bounds":{"x":bounds.x,"y":bounds.y,"width":bounds.width,"height":bounds.height},
            "output":{"width":board.width,"height":board.height}}),
        )
    }

    /// Shows this evaluated frame as the artboard has it, without the camera of the stage.
    pub(crate) fn leave_stage_camera(&mut self) {
        if self
            .motion_scene
            .as_deref()
            .is_some_and(|scene| scene.stage_camera)
            && let Some(frame) = &mut self.motion_frame
        {
            frame.camera = None;
        }
    }

    pub(crate) fn draw_camera_viewbox(&self, board: &Artboard) -> Option<(Artboard, f64)> {
        self.motion_scene
            .as_deref()
            .filter(|scene| scene.stage_camera)?;
        let camera = self.motion_frame.as_ref()?.camera?;
        Some((camera.bounds(board), camera.stage_scale()))
    }
}

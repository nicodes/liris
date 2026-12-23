//! The place of a picture that can change: a box and the way each picture fits in it.

use serde::{Deserialize, Serialize};

use crate::Layer;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotFit {
    /// The whole picture, as large as the box allows.
    Contain,
    /// No empty space in the box. The picture can be larger than the box.
    Cover,
    /// The exact box, with other proportions than the picture.
    Stretch,
}

impl std::str::FromStr for SlotFit {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "contain" => Ok(Self::Contain),
            "cover" => Ok(Self::Cover),
            "stretch" => Ok(Self::Stretch),
            _ => Err("fit is contain, cover or stretch".into()),
        }
    }
}

/// Changes to a slot. A missing value keeps the saved one.
#[derive(Clone, Copy, Debug, Default)]
pub struct SlotEdit {
    pub fit: Option<SlotFit>,
    /// The part of the free space that is left of and above the picture, from 0 to 1.
    pub anchor: Option<[f64; 2]>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Slot {
    #[serde(rename = "box")]
    area: [f64; 4],
    fit: SlotFit,
    anchor: [f64; 2],
}

impl Slot {
    pub(super) fn validate(&self) -> Result<(), String> {
        let [x, y, width, height] = self.area;
        if ![x, y].iter().all(|value| value.is_finite())
            || ![width, height]
                .iter()
                .all(|size| size.is_finite() && *size > 0.0)
            || !self.anchor.iter().all(|part| (0.0..=1.0).contains(part))
        {
            return Err(
                "a picture slot needs a box with a positive size and an anchor from 0 to 1".into(),
            );
        }
        Ok(())
    }

    /// The slot of a layer. A layer that somebody moved or resized has its present box as slot.
    /// A picture that somebody stretched stays stretched.
    pub(super) fn of(layer: &Layer, saved: Option<Self>, source: [u32; 2]) -> Self {
        let present = [layer.x, layer.y, layer.width, layer.height];
        let [across, down] = [
            layer.width / f64::from(source[0]),
            layer.height / f64::from(source[1]),
        ];
        let stretched = (across / down - 1.0).abs() > 0.01;
        match saved {
            Some(slot) if slot.place(source) == present => slot,
            _ => Self {
                area: present,
                fit: if stretched {
                    SlotFit::Stretch
                } else {
                    saved.map_or(SlotFit::Contain, |slot| slot.fit)
                },
                anchor: saved.map_or([0.5; 2], |slot| slot.anchor),
            },
        }
    }

    pub(super) fn edit(&mut self, edit: SlotEdit) -> Result<(), String> {
        self.fit = edit.fit.unwrap_or(self.fit);
        self.anchor = edit.anchor.unwrap_or(self.anchor);
        self.area[2] = edit.width.unwrap_or(self.area[2]);
        self.area[3] = edit.height.unwrap_or(self.area[3]);
        self.validate()
    }

    /// The position and size of a picture with these pixels.
    pub(super) fn place(&self, source: [u32; 2]) -> [f64; 4] {
        let [x, y, width, height] = self.area;
        let [across, down] = [width / f64::from(source[0]), height / f64::from(source[1])];
        let [w, h] = match self.fit {
            SlotFit::Stretch => [width, height],
            SlotFit::Contain if across <= down => [width, f64::from(source[1]) * across],
            SlotFit::Cover if across >= down => [width, f64::from(source[1]) * across],
            SlotFit::Contain | SlotFit::Cover => [f64::from(source[0]) * down, height],
        };
        [
            x + (width - w) * self.anchor[0],
            y + (height - h) * self.anchor[1],
            w,
            h,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_picture_keeps_its_proportions_inside_the_slot() {
        let mut slot = Slot {
            area: [10.0, 20.0, 200.0, 100.0],
            fit: SlotFit::Contain,
            anchor: [0.5; 2],
        };
        assert_eq!(slot.place([50, 50]), [60.0, 20.0, 100.0, 100.0]);
        assert_eq!(slot.place([400, 100]), [10.0, 45.0, 200.0, 50.0]);
        slot.edit(SlotEdit {
            fit: Some(SlotFit::Cover),
            anchor: Some([0.5, 1.0]),
            ..SlotEdit::default()
        })
        .unwrap();
        assert_eq!(slot.place([50, 50]), [10.0, -80.0, 200.0, 200.0]);
        slot.fit = SlotFit::Stretch;
        assert_eq!(slot.place([7, 9]), slot.area);
        assert!(
            slot.edit(SlotEdit {
                width: Some(0.0),
                ..SlotEdit::default()
            })
            .is_err()
        );
    }
}

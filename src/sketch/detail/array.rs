use super::*;

pub(super) const MAX_ARRAYS: usize = 16;
const MAX_ITEMS: usize = 64;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Array {
    pub(in crate::sketch) block: String,
    pub(in crate::sketch) layer: String,
    at: Position,
    pattern: Pattern,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Pattern {
    Rectangular {
        rows: usize,
        columns: usize,
        row_spacing: f64,
        column_spacing: f64,
    },
    Polar {
        center: Position,
        count: usize,
        sweep: f64,
        #[serde(default = "rotate_items")]
        rotate: bool,
    },
}

fn rotate_items() -> bool {
    true
}

impl Array {
    pub(super) fn references_corner_lines(&self, ids: [&str; 2]) -> bool {
        self.at.references_either(ids)
            || matches!(&self.pattern, Pattern::Polar { center, .. } if center.references_either(ids))
    }

    pub(super) fn convert_to_mm(&mut self, unit: SketchUnit) -> Result<(), String> {
        self.at.convert_to_mm(unit)?;
        match &mut self.pattern {
            Pattern::Rectangular {
                row_spacing,
                column_spacing,
                ..
            } => {
                *row_spacing = coordinate(*row_spacing * unit.mm())?;
                *column_spacing = coordinate(*column_spacing * unit.mm())?;
                Ok(())
            }
            Pattern::Polar { center, .. } => center.convert_to_mm(unit),
        }
    }

    pub(in crate::sketch) fn placements(
        &self,
        context: &Context<'_>,
    ) -> Result<Vec<(Point, f64)>, String> {
        let [x, y] = context.position(&self.at)?;
        match &self.pattern {
            Pattern::Rectangular {
                rows,
                columns,
                row_spacing,
                column_spacing,
            } => {
                if *rows == 0
                    || *columns == 0
                    || !rows
                        .checked_mul(*columns)
                        .is_some_and(|count| (1..=MAX_ITEMS).contains(&count))
                {
                    return Err(format!(
                        "A rectangular array requires positive rows and columns and at most {MAX_ITEMS} items"
                    ));
                }
                coordinate(*row_spacing)?;
                coordinate(*column_spacing)?;
                if (*rows > 1 && *row_spacing == 0.0) || (*columns > 1 && *column_spacing == 0.0) {
                    return Err("Spacing must be nonzero on every repeated axis".into());
                }
                (0..*rows)
                    .flat_map(|row| (0..*columns).map(move |column| (row, column)))
                    .map(|(row, column)| {
                        Ok((
                            [
                                coordinate(x + column as f64 * column_spacing)?,
                                coordinate(y + row as f64 * row_spacing)?,
                            ],
                            0.0,
                        ))
                    })
                    .collect()
            }
            Pattern::Polar {
                center,
                count,
                sweep,
                rotate,
            } => {
                if !(1..=MAX_ITEMS).contains(count) {
                    return Err(format!("A polar array requires 1 to {MAX_ITEMS} items"));
                }
                if !(-360.0..=360.0).contains(sweep) || *sweep == 0.0 {
                    return Err(
                        "Polar sweep must be nonzero and between -360 and 360 degrees".into(),
                    );
                }
                let [cx, cy] = context.position(center)?;
                if *count == 1 {
                    return Ok(vec![([x, y], 0.0)]);
                }
                let [dx, dy] = [x - cx, y - cy];
                if dx.hypot(dy) < MIN_LENGTH_MM {
                    return Err("The first polar placement must differ from the center".into());
                }
                let intervals = if sweep.abs() == 360.0 {
                    *count
                } else {
                    count - 1
                };
                (0..*count)
                    .map(|index| {
                        let angle = sweep * index as f64 / intervals as f64;
                        let (sin, cos) = angle.to_radians().sin_cos();
                        let at = [
                            coordinate(cx + dx * cos - dy * sin)?,
                            coordinate(cy + dx * sin + dy * cos)?,
                        ];
                        Ok((at, if *rotate { angle } else { 0.0 }))
                    })
                    .collect()
            }
        }
    }
}

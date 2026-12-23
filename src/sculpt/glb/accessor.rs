//! Reads the numbers of glTF accessors: every component type, normalized
//! integers, interleaved views and sparse replacement values.
use super::read::{Accessor, Root};

/// Size in bytes, the raw value, and the integer that stands for one.
type Component = (usize, fn(&[u8]) -> f64, f64);

fn component(kind: u32) -> Option<Component> {
    fn bytes<const N: usize>(data: &[u8]) -> [u8; N] {
        data[..N].try_into().expect("complete accessor component")
    }
    Some(match kind {
        5120 => (1, |data| f64::from(data[0] as i8), 127.0),
        5121 => (1, |data| f64::from(data[0]), 255.0),
        5122 => (
            2,
            |data| f64::from(i16::from_le_bytes(bytes(data))),
            32767.0,
        ),
        5123 => (
            2,
            |data| f64::from(u16::from_le_bytes(bytes(data))),
            65535.0,
        ),
        5125 => (4, |data| f64::from(u32::from_le_bytes(bytes(data))), 1.0),
        5126 => (4, |data| f64::from(f32::from_le_bytes(bytes(data))), 1.0),
        _ => return None,
    })
}

fn width(kind: &str) -> usize {
    match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => 0,
    }
}

struct Source<'a> {
    root: &'a Root,
    binary: &'a [u8],
}

impl Source<'_> {
    /// Copies `count` rows that start at one place in a buffer view.
    fn rows<const N: usize>(
        &self,
        view: usize,
        offset: usize,
        kind: u32,
        count: usize,
        strided: bool,
    ) -> Result<Vec<[f64; N]>, String> {
        let view = self
            .root
            .buffer_views
            .get(view)
            .ok_or("its bufferView does not exist")?;
        let (size, read, _) =
            component(kind).ok_or_else(|| format!("component type {kind} is not part of glTF"))?;
        let row = size * N;
        let stride = view.byte_stride.filter(|_| strided).unwrap_or(row);
        if stride < row {
            return Err(format!(
                "a byteStride of {stride} is smaller than one element"
            ));
        }
        let data = view.range(self.binary)?;
        let end = (count - 1)
            .checked_mul(stride)
            .and_then(|start| start.checked_add(row)?.checked_add(offset))
            .filter(|&end| end <= data.len())
            .ok_or("its data ends after its bufferView")?;
        Ok(data[offset..end]
            .chunks(stride)
            .map(|row| std::array::from_fn(|column| read(&row[column * size..])))
            .collect())
    }

    fn read<const N: usize>(&self, item: &Accessor) -> Result<Vec<[f64; N]>, String> {
        let mut values = match item.buffer_view {
            Some(view) => self.rows(
                view,
                item.byte_offset,
                item.component_type,
                item.count,
                true,
            )?,
            None => vec![[0.0; N]; item.count],
        };
        if let Some(sparse) = &item.sparse {
            if !(1..=item.count).contains(&sparse.count) {
                return Err("its sparse count is invalid".into());
            }
            let part = &sparse.indices;
            let targets: Vec<[f64; 1]> = self.rows(
                part.buffer_view,
                part.byte_offset,
                part.component_type,
                sparse.count,
                false,
            )?;
            let part = &sparse.values;
            let replacements: Vec<[f64; N]> = self.rows(
                part.buffer_view,
                part.byte_offset,
                item.component_type,
                sparse.count,
                false,
            )?;
            for ([target], replacement) in targets.into_iter().zip(replacements) {
                *values
                    .get_mut(target as usize)
                    .ok_or("a sparse index is outside the accessor")? = replacement;
            }
        }
        if item.normalized && item.component_type != 5126 {
            let (_, _, one) = component(item.component_type).ok_or("unknown component type")?;
            for value in values.iter_mut().flatten() {
                *value = (*value / one).max(-1.0);
            }
        }
        if values.iter().flatten().any(|value| !value.is_finite()) {
            return Err("it holds a value that is not a finite number".into());
        }
        Ok(values)
    }
}

/// Reads every element of an accessor. `use_of` names the data in an error,
/// such as `meshes[2] "Belt", primitive 1, POSITION`.
pub(super) fn read<const N: usize>(
    root: &Root,
    binary: &[u8],
    index: usize,
    limit: usize,
    use_of: &dyn Fn() -> String,
) -> Result<Vec<[f64; N]>, String> {
    let item = root
        .accessors
        .get(index)
        .ok_or_else(|| format!("{}: accessors[{index}] does not exist", use_of()))?;
    let problem = |reason: String| format!("{}: accessors[{index}]: {reason}", use_of());
    if width(&item.kind) != N {
        return Err(problem(format!(
            "type {} does not have {N} component{}",
            item.kind,
            if N == 1 { "" } else { "s" }
        )));
    }
    if item.count == 0 {
        return Err(problem("it is empty".into()));
    }
    if item.count > limit {
        return Err(problem(format!(
            "it has {} elements and Sculpt reads at most {limit} here",
            item.count
        )));
    }
    Source { root, binary }.read(item).map_err(problem)
}

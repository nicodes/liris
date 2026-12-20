use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    fmt,
};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{Document, PaintField, presentation, valid_layer_id, validate_value};

pub const MAX_COLOR_MODES: usize = 32;
pub const MAX_COLOR_MODE_VALUES: usize = 32_768;
pub(super) const MAX_MODE_KEY_BYTES: usize = 8 * 1024 * 1024;
pub(super) const BASE: &str = "base";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ColorMode {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(deserialize_with = "read_values")]
    pub(crate) values: BTreeMap<String, String>,
}

fn read_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Values;
    impl<'de> de::Visitor<'de> for Values {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt.write_str("a map of color token IDs to literal values")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            let mut key_bytes = 0;
            while let Some((id, literal)) = map.next_entry::<String, String>()? {
                key_bytes += id.len();
                if result.len() == MAX_COLOR_MODE_VALUES || key_bytes > MAX_MODE_KEY_BYTES {
                    return Err(de::Error::custom(
                        "color mode exceeds its value or key size limit",
                    ));
                }
                validate_value(&literal).map_err(de::Error::custom)?;
                if result.insert(id, literal).is_some() {
                    return Err(de::Error::custom("duplicate color mode value"));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(Values)
}

impl Document {
    pub(crate) fn active_mode(&self) -> &str {
        self.active_color_mode.as_deref().unwrap_or(BASE)
    }

    pub(super) fn color_mode_index(&self, mode: &str) -> Result<usize, String> {
        self.color_modes
            .iter()
            .position(|entry| entry.id == mode)
            .ok_or_else(|| format!("unknown color mode {mode:?}"))
    }

    pub(crate) fn add_color_mode(
        &mut self,
        id: String,
        name: Option<String>,
        from: Option<String>,
    ) -> Result<(), String> {
        if id == BASE || !valid_layer_id(&id) || id.len() > presentation::MAX_DISPLAY_NAME_BYTES {
            return Err(format!("invalid or reserved color mode ID {id:?}"));
        }
        if self.color_modes.iter().any(|mode| mode.id == id) {
            return Err(format!("duplicate color mode ID {id:?}"));
        }
        self.check_mode_budget(self.color_modes.len() + 1, None)?;
        let name = mode_name(&id, name.as_deref())?;
        let values = match from.as_deref().unwrap_or(BASE) {
            BASE => self
                .color_tokens
                .iter()
                .map(|token| (token.id.clone(), token.value.clone()))
                .collect(),
            source => self.color_modes[self.color_mode_index(source)?]
                .values
                .clone(),
        };
        self.color_modes.push(ColorMode { id, name, values });
        Ok(())
    }

    pub(crate) fn rename_color_mode(&mut self, id: &str, name: String) -> Result<(), String> {
        if id == BASE {
            return Err("the Base color mode cannot be renamed".into());
        }
        let index = self.color_mode_index(id)?;
        self.color_modes[index].name = mode_name(id, Some(&name))?;
        Ok(())
    }

    pub(crate) fn remove_color_mode(&mut self, id: &str) -> Result<(), String> {
        if id == BASE {
            return Err("the Base color mode cannot be removed".into());
        }
        let index = self.color_mode_index(id)?;
        self.color_modes.remove(index);
        self.board_color_modes.retain(|_, mode| mode != id);
        if self.active_mode() == id {
            self.use_color_mode(BASE)?;
        }
        Ok(())
    }

    pub(crate) fn set_board_color_mode(
        &mut self,
        id: &str,
        mode: Option<&str>,
    ) -> Result<(), String> {
        let boards = self.artboards();
        let board = boards
            .iter()
            .find(|board| board.id == id)
            .ok_or_else(|| format!("unknown artboard {id:?}"))?;
        if board.locked {
            return Err(format!("artboard {id:?} is locked"));
        }
        if self.managed_publication_board(id) {
            return Err("Use the publication page controls for managed publication boards".into());
        }
        match mode {
            None => {
                self.board_color_modes.remove(id);
            }
            Some(mode) => {
                if mode != BASE {
                    self.color_mode_index(mode)?;
                }
                self.board_color_modes
                    .insert(id.to_owned(), mode.to_owned());
            }
        }
        Ok(())
    }

    pub(crate) fn board_palette(&self, id: &str) -> Result<Cow<'_, Self>, String> {
        let Some(mode) = self
            .board_color_modes
            .get(id)
            .filter(|mode| mode.as_str() != self.active_mode())
        else {
            return Ok(Cow::Borrowed(self));
        };
        let mut view = self.clone();
        view.use_color_mode(mode)?;
        Ok(Cow::Owned(view))
    }

    pub(crate) fn retain_board_color_modes(&mut self) {
        if self.board_color_modes.is_empty() {
            return;
        }
        if let Some(boards) = &self.artboards {
            self.board_color_modes
                .retain(|id, _| boards.iter().any(|board| board.id == *id));
        } else {
            self.board_color_modes.retain(|id, _| id == "main");
        }
    }

    pub(crate) fn validate_board_color_modes(&self) -> Result<(), String> {
        if self.board_color_modes.is_empty() {
            return Ok(());
        }
        let boards = self.artboards();
        for (id, mode) in &self.board_color_modes {
            if !boards.iter().any(|board| board.id == *id) {
                return Err(format!("color mode refers to unknown artboard {id:?}"));
            }
            if mode != BASE {
                self.color_mode_index(mode)?;
            }
        }
        Ok(())
    }

    pub(crate) fn use_color_mode(&mut self, id: &str) -> Result<(), String> {
        let values = if id == BASE {
            self.color_tokens
                .iter()
                .map(|token| (token.id.as_str(), token.value.as_str()))
                .collect::<BTreeMap<_, _>>()
        } else {
            self.color_modes[self.color_mode_index(id)?]
                .values
                .iter()
                .map(|(token, value)| (token.as_str(), value.as_str()))
                .collect()
        };
        for layer in &mut self.layers {
            for field in [PaintField::Fill, PaintField::Stroke] {
                let (paint, token) = field.fields(layer);
                if let Some(token) = token {
                    let value = values.get(token.as_str()).ok_or_else(|| {
                        format!("missing value for color token {token:?} in mode {id:?}")
                    })?;
                    (*value).clone_into(paint);
                }
            }
        }
        self.active_color_mode = (id != BASE).then(|| id.to_owned());
        Ok(())
    }

    pub(super) fn check_mode_budget(
        &self,
        modes: usize,
        add_token: Option<&str>,
    ) -> Result<(), String> {
        if modes == 0 {
            return Ok(());
        }
        if modes > MAX_COLOR_MODES {
            return Err(format!(
                "a document allows at most {MAX_COLOR_MODES} extra color modes"
            ));
        }
        let tokens = self.color_tokens.len() + usize::from(add_token.is_some());
        if tokens.saturating_mul(modes) > MAX_COLOR_MODE_VALUES {
            return Err(format!(
                "color modes exceed {MAX_COLOR_MODE_VALUES} extra values"
            ));
        }
        let key_bytes = self
            .color_tokens
            .iter()
            .map(|token| token.id.len())
            .sum::<usize>()
            .saturating_add(add_token.unwrap_or_default().len());
        if key_bytes.saturating_mul(modes) > MAX_MODE_KEY_BYTES {
            return Err("color modes exceed the duplicated token ID byte limit".into());
        }
        Ok(())
    }

    pub(super) fn validate_color_modes(
        &self,
        tokens: &std::collections::HashMap<&str, &str>,
    ) -> Result<(), String> {
        self.check_mode_budget(self.color_modes.len(), None)?;
        let mut modes = HashSet::new();
        for mode in &self.color_modes {
            if mode.id == BASE
                || mode.id.len() > presentation::MAX_DISPLAY_NAME_BYTES
                || !valid_layer_id(&mode.id)
                || !modes.insert(mode.id.as_str())
            {
                return Err(format!("invalid or duplicate color mode ID {:?}", mode.id));
            }
            presentation::validate_name(&mode.name)?;
            if mode.name.is_empty() {
                return Err("color mode requires a display name".into());
            }
            if mode.values.len() != tokens.len()
                || mode
                    .values
                    .keys()
                    .any(|key| !tokens.contains_key(key.as_str()))
            {
                return Err(format!(
                    "color mode {:?} must have exactly one value for each color token",
                    mode.id
                ));
            }
        }
        if self.active_mode() != BASE {
            self.color_mode_index(self.active_mode())?;
        }
        Ok(())
    }
}

fn mode_name(id: &str, name: Option<&str>) -> Result<String, String> {
    let name = name.filter(|name| !name.is_empty()).unwrap_or(id);
    presentation::validate_name(name)?;
    Ok(name.into())
}

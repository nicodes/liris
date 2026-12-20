use serde::{Deserialize, Serialize};

use crate::{
    Document,
    episode::brand::{BrandLayout, BrandLayoutRole, ResolvedBrandStyle},
    valid_hex_paint, valid_layer_id,
};

use super::{GraphicBox, GraphicContent, GraphicSpec, GraphicStyle};

/// An explicit association with the project's installed channel style.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphicBrandBinding {
    pub layout: Option<String>,
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub accent: Option<String>,
    pub inherit_font: bool,
    pub overrides: GraphicStyleOverrides,
}

impl Default for GraphicBrandBinding {
    fn default() -> Self {
        Self {
            layout: None,
            foreground: None,
            background: None,
            accent: None,
            inherit_font: true,
            overrides: GraphicStyleOverrides::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphicStyleOverrides {
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub accent: Option<String>,
    pub font: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GraphicBrandReference {
    pub kit_id: String,
    pub version: u32,
    pub layout: Option<String>,
}

impl GraphicBrandBinding {
    pub(super) fn validate(&self) -> Result<(), String> {
        if [
            self.layout.as_deref(),
            self.foreground.as_deref(),
            self.background.as_deref(),
            self.accent.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|id| id.len() > 128 || !valid_layer_id(id))
        {
            return Err("Use valid brand color and layout IDs".into());
        }
        if [
            &self.overrides.foreground,
            &self.overrides.background,
            &self.overrides.accent,
        ]
        .into_iter()
        .filter_map(Option::as_deref)
        .any(|color| color.len() != 7 || !valid_hex_paint(color))
            || self.overrides.font.as_deref().is_some_and(|font| {
                font.len() != 64 || !font.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            return Err("Use valid graphic color overrides and an embedded font ID".into());
        }
        Ok(())
    }

    fn apply_local(&self, style: &mut GraphicStyle) {
        for (color, local) in [
            (&mut style.foreground, &self.overrides.foreground),
            (&mut style.background, &self.overrides.background),
            (&mut style.accent, &self.overrides.accent),
        ] {
            if let Some(local) = local {
                color.clone_from(local);
            }
        }
        if let Some(font) = &self.overrides.font {
            style.font = Some(font.clone());
        }
    }
}

impl GraphicSpec {
    pub(super) fn local_fonts(&self) -> impl Iterator<Item = &str> {
        self.style.font.as_deref().into_iter().chain(
            self.brand
                .as_ref()
                .and_then(|brand| brand.overrides.font.as_deref()),
        )
    }

    pub(super) fn resolve_brand(
        &self,
        doc: &Document,
        diagnostics: &mut Vec<String>,
    ) -> (GraphicBox, GraphicStyle, Option<GraphicBrandReference>) {
        let placement = self.box_at_creation();
        let mut style = self.style.clone();
        let Some(binding) = &self.brand else {
            return (placement, style, None);
        };
        let Some(brand) = doc.resolved_brand_style() else {
            diagnostics.push(
                "The channel kit is missing. Using the graphic's saved style and placement.".into(),
            );
            binding.apply_local(&mut style);
            return (placement, style, None);
        };
        style.foreground = color(&brand, &binding.foreground, &brand.foreground, diagnostics);
        style.background = color(&brand, &binding.background, &brand.background, diagnostics);
        style.accent = color(&brand, &binding.accent, &brand.accent, diagnostics);
        if binding.inherit_font && brand.font_asset.is_some() {
            style.font.clone_from(&brand.font_asset);
        }
        binding.apply_local(&mut style);
        let layout = if self.placement.is_some() {
            None
        } else if let Some(id) = &binding.layout {
            let layout = brand.layouts.iter().find(|layout| &layout.id == id);
            if layout.is_none() {
                diagnostics.push(format!(
                    "Brand layout {id:?} is missing. Using the graphic's default placement."
                ));
            }
            layout
        } else {
            let role = match self.content {
                GraphicContent::Title { .. } => Some(BrandLayoutRole::Title),
                GraphicContent::LowerThird { .. } => Some(BrandLayoutRole::LowerThird),
                _ => None,
            };
            role.and_then(|role| brand.layouts.iter().find(|layout| layout.role == role))
        };
        let (placement, layout) = match layout.map(|layout| (layout_box(layout), &layout.id)) {
            Some((resolved, id)) if resolved.width >= 100 && resolved.height >= 70 => {
                (resolved, Some(id.clone()))
            }
            Some((_, id)) => {
                diagnostics.push(format!("Brand layout {id:?} is too small for an editable graphic. Using its default placement."));
                (placement, None)
            }
            None => (placement, None),
        };
        (
            placement,
            style,
            Some(GraphicBrandReference {
                kit_id: brand.kit_id,
                version: brand.version,
                layout,
            }),
        )
    }
}

fn layout_box(layout: &BrandLayout) -> GraphicBox {
    let tenth = |value: u16| (value + 5) / 10;
    let x = tenth(layout.x_bp);
    let y = tenth(layout.y_bp);
    GraphicBox {
        x,
        y,
        width: tenth(layout.x_bp + layout.width_bp) - x,
        height: tenth(layout.y_bp + layout.height_bp) - y,
    }
}

fn color(
    brand: &ResolvedBrandStyle,
    token: &Option<String>,
    fallback: &str,
    diagnostics: &mut Vec<String>,
) -> String {
    if let Some(token) = token {
        if let Some(value) = brand.colors.get(token) {
            return value.clone();
        }
        diagnostics.push(format!(
            "Brand color {token:?} is missing. Using the channel default."
        ));
    }
    fallback.to_owned()
}

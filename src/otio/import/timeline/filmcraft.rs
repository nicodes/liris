use serde_json::Value;

pub(super) fn check_clip(
    vendor: &Value,
    dimensions: (u32, u32),
    video: bool,
) -> Result<(), String> {
    if vendor.is_null() {
        return Ok(());
    }
    let vendor = vendor
        .as_object()
        .ok_or("Invalid FilmCraft clip metadata in OpenTimelineIO package")?;
    if vendor.keys().any(|key| {
        !matches!(
            key.as_str(),
            "custom_label_color"
                | "duration_ticks"
                | "effects"
                | "enabled"
                | "gain_db"
                | "group"
                | "label"
                | "link"
                | "markers"
                | "muted"
                | "scale_to_frame"
                | "source_in_ticks"
        )
    }) || !empty_array(vendor.get("markers"))
        || vendor
            .get("gain_db")
            .is_some_and(|gain| gain.as_f64() != Some(0.0))
        || vendor
            .get("scale_to_frame")
            .is_some_and(|scale| scale.as_bool() != Some(false))
        || vendor
            .get("muted")
            .is_some_and(|muted| muted.as_bool() != Some(false))
        || vendor
            .get("enabled")
            .is_some_and(|enabled| enabled.as_bool() != Some(true))
        || vendor.get("group").is_some_and(|group| !group.is_null())
    {
        return Err(
            "OpenTimelineIO clip uses unsupported FilmCraft mix, scaling, or group settings".into(),
        );
    }
    let Some(effects) = vendor.get("effects") else {
        return Ok(());
    };
    let effects = effects
        .as_array()
        .ok_or("Invalid FilmCraft effect list in OpenTimelineIO clip")?;
    for effect in effects {
        check_effect(effect, dimensions, video)?;
    }
    Ok(())
}

fn check_effect(effect: &Value, dimensions: (u32, u32), video: bool) -> Result<(), String> {
    let name = effect
        .get("effect")
        .and_then(Value::as_str)
        .ok_or("Invalid FilmCraft effect in OpenTimelineIO clip")?;
    let unsupported = || format!("OpenTimelineIO clip uses unsupported FilmCraft effect {name:?}");
    let enabled = effect
        .get("enabled")
        .map(|enabled| enabled.as_bool().ok_or_else(unsupported))
        .transpose()?
        .unwrap_or(true);
    if !empty_array(effect.get("masks"))
        || effect.get("layer").is_some_and(|layer| !layer.is_null())
    {
        return Err(unsupported());
    }
    let parameters = effect
        .get("params")
        .map(|params| params.as_object().ok_or_else(unsupported))
        .transpose()?;
    if parameters
        .into_iter()
        .flat_map(|params| params.values())
        .any(|parameter| !parameter.is_object() || !empty_array(parameter.get("keyframes")))
    {
        return Err(unsupported());
    }
    if !enabled {
        return Ok(());
    }

    let allowed = if video {
        matches!(name, "motion" | "opacity" | "time_remap")
    } else {
        matches!(name, "volume" | "channel_volume" | "panner")
    };
    if !allowed
        || effect.as_object().is_some_and(|fields| {
            fields.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "effect"
                        | "enabled"
                        | "essential"
                        | "layer"
                        | "masks"
                        | "params"
                        | "post_fader"
                )
            })
        })
        || effect
            .get("post_fader")
            .is_some_and(|flag| flag.as_bool() != Some(false))
        || parameters
            .into_iter()
            .flat_map(|params| params.iter())
            .any(|(key, parameter)| {
                parameter.as_object().is_some_and(|fields| {
                    fields
                        .keys()
                        .any(|key| !matches!(key.as_str(), "keyframes" | "value"))
                }) || !neutral(name, key, &parameter["value"], dimensions)
            })
    {
        return Err(unsupported());
    }
    Ok(())
}

fn empty_array(field: Option<&Value>) -> bool {
    field.is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
}

fn neutral(effect: &str, field: &str, value: &Value, dimensions: (u32, u32)) -> bool {
    let Some(parts) = value.as_object().filter(|parts| parts.len() == 1) else {
        return false;
    };
    let float = |expected| parts.get("Float").and_then(Value::as_f64) == Some(expected);
    let boolean = |expected| parts.get("Bool").and_then(Value::as_bool) == Some(expected);
    match (effect, field) {
        ("motion", "anchor" | "position") => {
            let Some(point) = parts.get("Vec2").and_then(Value::as_object) else {
                return false;
            };
            point.len() == 2
                && point.get("x").and_then(Value::as_f64) == Some(f64::from(dimensions.0) / 2.0)
                && point.get("y").and_then(Value::as_f64) == Some(f64::from(dimensions.1) / 2.0)
        }
        ("motion", "rotation" | "anti_flicker")
        | ("volume", "level")
        | ("channel_volume", "left" | "right")
        | ("panner", "balance") => float(0.0),
        ("motion", "scale" | "scale_width") | ("opacity", "opacity") | ("time_remap", "speed") => {
            float(100.0)
        }
        ("motion", "uniform_scale") => boolean(true),
        ("volume" | "channel_volume", "bypass") => boolean(false),
        ("opacity", "blend") => parts.get("Choice").and_then(Value::as_u64) == Some(0),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filmcraft_defaults_are_accepted_for_each_media_kind() {
        let dimensions = (65, 31);
        check_clip(&json!({}), dimensions, true).unwrap();
        check_clip(
            &json!({
                "gain_db":0,
                "scale_to_frame":false,
                "effects":[
                    {"effect":"motion","params":{
                        "anchor":{"value":{"Vec2":{"x":32.5,"y":15.5}}},
                        "position":{"value":{"Vec2":{"x":32.5,"y":15.5}}},
                        "scale":{"value":{"Float":100}}
                    }},
                    {"effect":"opacity","params":{"blend":{"value":{"Choice":0}}}},
                    {"effect":"time_remap","params":{"speed":{"value":{"Float":100}}}},
                    {"effect":"unrecognized","enabled":false}
                ]
            }),
            dimensions,
            true,
        )
        .unwrap();
        check_clip(
            &json!({"effects":[
                {"effect":"volume","params":{"level":{"value":{"Float":0}}}},
                {"effect":"channel_volume","params":{"right":{"value":{"Float":0}}}},
                {"effect":"panner","params":{"balance":{"value":{"Float":0}}}}
            ]}),
            dimensions,
            false,
        )
        .unwrap();
    }

    #[test]
    fn filmcraft_effects_that_change_picture_or_sound_are_rejected() {
        for effect in [
            json!({"effect":"motion","params":{"position":{"value":{"Vec2":{"x":31,"y":16}}}}}),
            json!({"effect":"motion","params":{"rotation":{"value":{"Float":1}}}}),
            json!({"effect":"time_remap","params":{"speed":{"value":{"Float":150}}}}),
            json!({"effect":"opacity","params":{"blend":{"value":{"Choice":1}}}}),
            json!({"effect":"opacity","params":{"opacity":{"value":{"Float":100},"keyframes":[{}]}}}),
            json!({"effect":"opacity","masks":[{}]}),
            json!({"effect":"unknown"}),
            json!({"effect":"volume","params":{"level":{"value":{"Float":0}}}}),
        ] {
            assert!(check_clip(&json!({"effects":[effect]}), (64, 32), true).is_err());
        }
        for vendor in [
            json!({"gain_db":1}),
            json!({"fade_in":3}),
            json!({"muted":true}),
            json!({"scale_to_frame":true}),
            json!({"effects":[{"effect":"panner","params":{"balance":{"value":{"Float":1}}}}]}),
        ] {
            assert!(check_clip(&vendor, (64, 32), false).is_err());
        }
    }
}

use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::sync::OnceLock;
#[derive(Clone, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub backend: String,
    pub write: bool,
    #[serde(rename = "inputSchema")]
    pub input: Value,
    #[serde(rename = "outputSchema")]
    pub output: Value,
    pub annotations: Value,
}
pub fn tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        serde_json::from_str(include_str!("../plugin/LightroomMCP.lrplugin/tools.json"))
            .expect("embedded tool contracts are invalid")
    })
}
pub fn get(name: &str) -> Result<&'static Tool> {
    tools()
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| anyhow::anyhow!("UNKNOWN_TOOL: {name}"))
}
pub fn validate(name: &str, args: &Value) -> Result<&'static Tool> {
    let tool = get(name)?;
    schema(&tool.input, args, "arguments", 0)?;
    for key in ["photo_id", "source_id"] {
        if let Some(v) = args.get(key) {
            reference(v, args)?;
        }
    }
    for key in ["photo_ids", "target_ids"] {
        if let Some(a) = args[key].as_array() {
            for v in a {
                reference(v, args)?;
            }
        }
    }
    if args.get("altitude").is_some() && args["clear_altitude"] == true {
        bail!("altitude and clear_altitude cannot be combined");
    }
    if name == "set_develop_settings" {
        curves(&args["settings"])?;
        if let Some(edits) = args["edits"].as_array() {
            for edit in edits {
                reference(&edit["photo_ref"], args)?;
                curves(&edit["settings"])?;
            }
        }
    }
    if name == "export_photos" && args["format"] == "original" && args["strip_gps"] != false {
        bail!(
            "Original files cannot be sanitized. Explicitly set strip_gps:false or choose a rendered format."
        );
    }
    if name == "set_metadata" || name == "set_location" {
        ensure!(
            args.as_object().is_some_and(|o| o.len() > 2),
            "Supply at least one metadata field"
        );
    }
    if name == "set_keywords" {
        ensure!(
            args.get("add_keywords").is_some() || args.get("remove_keywords").is_some(),
            "Supply keywords to add or remove"
        );
    }
    Ok(tool)
}
fn reference(v: &Value, args: &Value) -> Result<()> {
    let raw = v
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Photo selector must be a string"))?;
    ensure!(
        !raw.is_empty() && !raw.chars().any(char::is_control),
        "Invalid photo selector"
    );
    let cat = args["catalog_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("catalog_id is required"))?;
    if let Some(id) = raw.strip_prefix(&format!("{cat}:")) {
        ensure!(valid_local_id(id), "Malformed photo reference");
        return Ok(());
    }
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        ensure!(valid_local_id(raw), "Invalid local photo ID");
        return Ok(());
    }
    // Cross-platform syntax checks; the adapter enforces its own native platform.
    let absolute = raw.starts_with('/') || raw.starts_with(r"\\") || {
        let b = raw.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
    };
    if absolute {
        ensure!(
            !raw.replace('\\', "/")
                .split('/')
                .any(|s| s == ".." || s == "."),
            "Dot path segments are not accepted"
        );
    } else {
        ensure!(
            !raw.contains(['/', '\\', ':']) && raw != "." && raw != "..",
            "Use an exact filename, absolute path, or active catalog reference"
        );
    }
    Ok(())
}
fn valid_local_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('0')
        && id.len() <= 15
        && id.bytes().all(|b| b.is_ascii_digit())
}
/// The intentionally small JSON Schema subset emitted by generate_contracts.py.
/// The contract tests reject unimplemented validation keywords.
pub fn schema(s: &Value, v: &Value, path: &str, depth: usize) -> Result<()> {
    ensure!(depth <= 32, "Schema nesting too deep");
    if let Some(forbidden) = s.get("not") {
        ensure!(
            schema(forbidden, v, path, depth + 1).is_err(),
            "{path}: incompatible fields"
        );
    }
    if let Some(branches) = s["anyOf"].as_array() {
        ensure!(
            branches
                .iter()
                .any(|b| schema(b, v, path, depth + 1).is_ok()),
            "{path}: no permitted alternative matched"
        );
    }
    if let Some(values) = s["enum"].as_array() {
        ensure!(values.contains(v), "{path}: unsupported enum value");
    }
    if let Some(t) = s["type"].as_str() {
        let valid = match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "number" => v.is_number(),
            "integer" => v
                .as_f64()
                .is_some_and(|n| n.is_finite() && n.fract() == 0.0),
            _ => false,
        };
        ensure!(valid, "{path}: expected {t}");
    }
    if let Some(o) = v.as_object() {
        if let Some(req) = s["required"].as_array() {
            for k in req {
                ensure!(
                    o.contains_key(k.as_str().unwrap_or("")),
                    "{path}: missing {k}"
                );
            }
        }
        if let Some(min) = s["minProperties"].as_u64() {
            ensure!(o.len() >= min as usize, "{path}: object is empty");
        }
        for (k, child) in o {
            if let Some(cs) = s["properties"].get(k) {
                schema(cs, child, &format!("{path}.{k}"), depth + 1)?;
            } else if s["additionalProperties"] == false {
                bail!("{path}: unknown property {k}");
            }
        }
    }
    if let Some(a) = v.as_array() {
        ensure!(
            a.len() >= s["minItems"].as_u64().unwrap_or(0) as usize,
            "{path}: too few items"
        );
        ensure!(
            a.len() <= s["maxItems"].as_u64().unwrap_or(u64::MAX) as usize,
            "{path}: too many items"
        );
        let mut seen = std::collections::HashSet::new();
        for (i, item) in a.iter().enumerate() {
            if s["uniqueItems"] == true {
                ensure!(seen.insert(item), "{path}: duplicate item");
            }
            if s.get("items").is_some() {
                schema(&s["items"], item, &format!("{path}[{i}]"), depth + 1)?;
            }
        }
    }
    if let Some(text) = v.as_str() {
        let n = text.chars().count() as u64;
        ensure!(
            n >= s["minLength"].as_u64().unwrap_or(0)
                && n <= s["maxLength"].as_u64().unwrap_or(u64::MAX),
            "{path}: invalid string length"
        );
    }
    if let Some(n) = v.as_f64() {
        ensure!(n.is_finite(), "{path}: number must be finite");
        if let Some(lo) = s["minimum"].as_f64() {
            ensure!(n >= lo, "{path}: below minimum");
        }
        if let Some(hi) = s["maximum"].as_f64() {
            ensure!(n <= hi, "{path}: above maximum");
        }
    }
    Ok(())
}
pub fn curves(settings: &Value) -> Result<()> {
    if let Some(o) = settings.as_object() {
        for (k, v) in o {
            if k.starts_with("ToneCurvePV2012") {
                let a = v
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("Curve must be an array"))?;
                ensure!(
                    (4..=64).contains(&a.len()) && a.len() % 2 == 0,
                    "Curve needs 2–32 pairs"
                );
                ensure!(
                    a[0] == 0 && a[a.len() - 2] == 255,
                    "Curve endpoints must be 0 and 255"
                );
                for i in (2..a.len()).step_by(2) {
                    ensure!(
                        a[i].as_f64() > a[i - 2].as_f64(),
                        "Curve inputs must increase"
                    );
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn large_membership_validation_rejects_duplicates_without_reordering_inputs() {
        let refs = (1..=10_000)
            .map(|i| json!(format!("c:{i}")))
            .collect::<Vec<_>>();
        let mut args = json!({"catalog_id":"c","photo_refs":refs});
        let original = args.clone();
        validate("create_contact_sheet", &args).unwrap();
        assert_eq!(args, original);
        args["photo_refs"][9_999] = args["photo_refs"][0].clone();
        assert!(
            validate("create_contact_sheet", &args)
                .err()
                .expect("duplicate must fail")
                .to_string()
                .contains("duplicate")
        );
        let unique = json!({"type":"array","uniqueItems":true});
        assert!(schema(&unique, &json!([{"a":1,"b":2},{"b":2,"a":1}]), "test", 0).is_err());
        assert!(schema(&unique, &json!(["1", 1, true]), "test", 0).is_ok());
    }
    #[test]
    fn bulk_develop_forms_validate_nested_references_curves_and_exclusivity() {
        let mut a =
            json!({"catalog_id":"c","edits":[{"photo_ref":"c:1","settings":{"Exposure2012":0.5}}]});
        assert!(validate("set_develop_settings", &a).is_ok());
        a["edits"][0]["photo_ref"] = json!("other:1");
        assert!(validate("set_develop_settings", &a).is_err());
        a["edits"][0]["photo_ref"] = json!("c:1");
        a["edits"][0]["settings"] = json!({"ToneCurvePV2012":[0,0,200,200,100,100,255,255]});
        assert!(validate("set_develop_settings", &a).is_err());
        a["edits"][0]["settings"] = json!({"Exposure2012":0.5});
        a["expected_settings"] = json!({});
        assert!(validate("set_develop_settings", &a).is_err());
        assert!(
            validate(
                "get_develop_settings",
                &json!({"catalog_id":"c","photo_ids":["c:1","c:2"]})
            )
            .is_ok()
        );
        assert!(
            validate(
                "get_develop_settings",
                &json!({"catalog_id":"c","photo_ids":["c:1"],"photo_id":"c:2"})
            )
            .is_err()
        );
        assert!(validate("get_develop_settings", &json!({"catalog_id":"c"})).is_err());
    }
    #[test]
    fn unknown_tool_denied() {
        assert!(validate("set_selection", &json!({})).is_err());
    }
    #[test]
    fn strict_edit_and_catalog() {
        let a = json!({"catalog_id":"c", "photo_id":"c:1","settings":{"Exposure2012":true}});
        assert!(validate("set_develop_settings", &a).is_err());
        let a = json!({"catalog_id":"c", "photo_id":"d:1","settings":{"Exposure2012":0.5}});
        assert!(validate("set_develop_settings", &a).is_err());
        let a = json!({"catalog_id":"c", "photo_id":"c:1","settings":{"Exposure2012":0.5}});
        assert!(validate("set_develop_settings", &a).is_ok());
    }
    #[test]
    fn canonical_photo_reference() {
        for id in ["c:0", "c:01", "c:9007199254740992"] {
            assert!(
                validate(
                    "get_develop_settings",
                    &json!({"catalog_id":"c","photo_id":id})
                )
                .is_err()
            );
        }
    }
    #[test]
    fn compatible_selectors_are_strings_and_stay_catalog_bound() {
        for id in [
            "42",
            "DSC_1234.NEF",
            "/photos/Autumn/DSC_1234.NEF",
            r"C:\Photos\DSC_1234.NEF",
            r"\\server\photos\DSC_1234.NEF",
        ] {
            assert!(
                validate(
                    "get_develop_settings",
                    &json!({"catalog_id":"c","photo_id":id})
                )
                .is_ok(),
                "{id}"
            );
        }
        for id in [
            "../photo.jpg",
            "sub/photo.jpg",
            "d:4",
            "C:\\photos\\..\\secret.jpg",
        ] {
            assert!(
                validate(
                    "get_develop_settings",
                    &json!({"catalog_id":"c","photo_id":id})
                )
                .is_err(),
                "{id}"
            );
        }
        assert!(
            validate(
                "get_develop_settings",
                &json!({"catalog_id":"c","photo_id":42})
            )
            .is_err()
        );
    }
    #[test]
    fn curve_order() {
        assert!(curves(&json!({"ToneCurvePV2012":[0,0,0,4,255,255]})).is_err());
    }
}

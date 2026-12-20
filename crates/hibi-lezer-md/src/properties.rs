use rquickjs::Function;
use serde_json::Value;

use super::Parser;

fn decode<T: serde::de::DeserializeOwned>(result: rquickjs::Result<String>) -> Result<T, String> {
    let json = result.map_err(|err| err.to_string())?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    serde_json::from_value(value["value"].clone()).map_err(|err| err.to_string())
}

impl Parser {
    /// A property's key, type and display value, in document order.
    pub fn properties(&self, yaml: &str) -> Result<Vec<(String, String, String)>, String> {
        decode(self.yaml().and_then(|js| {
            js.with(|ctx| {
                let function: Function = ctx.globals().get("previewPropertyList")?;
                function.call((yaml,))
            })
        }))
    }

    pub fn update_property(
        &self,
        yaml: &str,
        key: &str,
        kind: &str,
        value: &str,
        create: bool,
    ) -> Result<String, String> {
        decode(self.yaml().and_then(|js| {
            js.with(|ctx| {
                let function: Function = ctx.globals().get("previewUpdateProperty")?;
                function.call((yaml, key, kind, value, create))
            })
        }))
    }

    pub fn validate_properties(&self, yaml: &str) -> Result<(), String> {
        decode::<bool>(self.yaml().and_then(|js| {
            js.with(|ctx| {
                let function: Function = ctx.globals().get("previewValidateProperties")?;
                function.call((yaml,))
            })
        }))
        .map(|_| ())
    }

    /// Tags and their zero-based lines within the YAML block.
    pub fn property_tags(&self, yaml: &str) -> rquickjs::Result<Vec<(String, usize)>> {
        self.yaml()?.with(|ctx| {
            let function: Function = ctx.globals().get("previewPropertyTags")?;
            let tags: Vec<Vec<String>> = function.call((yaml,))?;
            Ok(tags
                .into_iter()
                .filter_map(|tag| {
                    let [name, line]: [String; 2] = tag.try_into().ok()?;
                    Some((name, line.parse().ok()?))
                })
                .collect())
        })
    }
}

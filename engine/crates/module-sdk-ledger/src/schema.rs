//! The JSON Schema of a method's result where a type cannot give it: a shared envelope, the fields
//! of a register.

use engine::FieldMeta;
use engine::platform::api::openrpc::{bodies, components, extensions, result_component};
use serde_json::{Map, Value};

// surface: the result schema of a method that returns a shared envelope (`Document`, `CatalogItem`)
pub fn envelope(name: &str) -> Option<Value> {
    result_component(name)
}

// surface: the schema of the value of one declared field
pub fn field(f: &FieldMeta) -> Value {
    bodies::field(f)
}

// surface: the key by which an object schema names the body it holds (`catalog:<type>`)
pub const BODY_REF: &str = extensions::Ext::BodyRef.key();

// surface: the shared schemas of the API, for a test that validates a result against its schema
pub fn shared() -> Map<String, Value> {
    components::shared()
}

use serde::Serialize;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn detect(bytes: &[u8]) -> Option<String> {
    mpp_reader::detect(bytes).map(|format| match format {
        mpp_reader::FormatId::Mpp14 => "mpp14".to_owned(),
        mpp_reader::FormatId::Mspdi => "mspdi".to_owned(),
        _ => "unknown".to_owned(),
    })
}

#[wasm_bindgen]
pub fn read(bytes: &[u8]) -> Result<JsValue, JsValue> {
    into_js(mpp_reader::read(bytes))
}

#[wasm_bindgen(js_name = readWithOptions)]
pub fn read_with_options(
    bytes: &[u8],
    preserve_unknown_fields: bool,
    include_custom_flags: Option<bool>,
) -> Result<JsValue, JsValue> {
    let options = mpp_reader::ReadOptions {
        preserve_unknown_fields,
        include_custom_flags: include_custom_flags.unwrap_or(true),
    };
    into_js(mpp_reader::read_with_options(bytes, &options))
}

fn into_js(result: Result<mpp_reader::Decoded, mpp_reader::ReadError>) -> Result<JsValue, JsValue> {
    match result {
        Ok(decoded) => decoded
            .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
            .map_err(|error| js_sys::Error::new(&error.to_string()).into()),
        Err(error) => {
            let js_error = js_sys::Error::new(&error.to_string());
            let _ = js_sys::Reflect::set(
                js_error.as_ref(),
                &JsValue::from_str("code"),
                &JsValue::from_str(error.code()),
            );
            Err(js_error.into())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_non_container_during_detection() {
        assert_eq!(super::detect(b"not a project"), None);
    }

    #[test]
    fn names_each_detected_format() {
        let mpp = include_bytes!("../../../fixtures/mpp14/01_manual_basic.mpp");
        assert_eq!(super::detect(mpp).as_deref(), Some("mpp14"));
        let xml = include_bytes!("../../../fixtures/mpp14/10_assignments.xml");
        assert_eq!(super::detect(xml).as_deref(), Some("mspdi"));
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod wasm_tests {
    use js_sys::{Array, Map, Reflect};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_test::*;

    #[wasm_bindgen_test]
    fn decoded_maps_are_plain_javascript_objects() {
        let bytes = include_bytes!("../../../fixtures/mpp14/01_manual_basic.mpp");
        let decoded = super::read(bytes).unwrap();
        let project = Reflect::get(&decoded, &JsValue::from_str("project")).unwrap();
        let tasks = Reflect::get(&project, &JsValue::from_str("tasks")).unwrap();
        assert!(Array::is_array(&tasks));

        let task = Array::from(&tasks).get(0);
        let extended = Reflect::get(&task, &JsValue::from_str("extended")).unwrap();
        assert!(extended.is_object());
        assert!(!extended.is_instance_of::<Map>());

        let work = Reflect::get(&task, &JsValue::from_str("work")).unwrap();
        assert!(work.is_object());
        assert!(!work.is_instance_of::<Map>());
    }

    #[wasm_bindgen_test]
    fn reads_ms_project_xml() {
        let bytes = include_bytes!("../../../fixtures/mpp14/10_assignments.xml");
        assert_eq!(super::detect(bytes).as_deref(), Some("mspdi"));
        let decoded = super::read(bytes).unwrap();
        let source = Reflect::get(&decoded, &JsValue::from_str("source")).unwrap();
        let format = Reflect::get(&source, &JsValue::from_str("format")).unwrap();
        assert_eq!(format.as_string().as_deref(), Some("mspdi"));
        let project = Reflect::get(&decoded, &JsValue::from_str("project")).unwrap();
        let tasks = Reflect::get(&project, &JsValue::from_str("tasks")).unwrap();
        assert_eq!(Array::from(&tasks).length(), 16);
    }
}

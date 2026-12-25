use js_sys::{Array, ArrayBuffer, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, JsValue>;
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FILE_OUTPUT: usize = 32 * 1024 * 1024;
pub const MAX_CONTEXT: usize = 64 * 1024;

pub fn error(code: &str) -> JsValue {
    let error = js_sys::Error::new(code);
    error.set_name("GenCypherError");
    error.into()
}

pub fn core_error(value: gen_cypher::Error) -> JsValue {
    use gen_cypher::Error;
    error(match value {
        Error::Authentication | Error::InvalidFormat(_) => "E_AUTHENTICATION",
        Error::InvalidArgument(_) => "E_INVALID_ARGUMENT",
        Error::Limit(_) => "E_LIMIT",
        Error::Crypto("secure random source unavailable") => "E_RANDOM",
        Error::Crypto(_) => "E_CRYPTO",
        Error::Io(_) => "E_IO",
    })
}

// Take JsValue rather than a numeric slice: wasm-bindgen must not allocate an
// unbounded, unguarded temporary copy before Rust validates the input.
pub fn bytes(value: &JsValue, maximum: usize) -> Result<Zeroizing<Vec<u8>>> {
    let array = value
        .dyn_ref::<Uint8Array>()
        .ok_or_else(|| error("E_INVALID_ARGUMENT"))?;
    // SharedArrayBuffer is intentionally excluded: no concurrently mutable
    // secret or message can race validation/copying at this boundary.
    if !array.buffer().is_instance_of::<ArrayBuffer>() {
        return Err(error("E_INVALID_ARGUMENT"));
    }
    let length = array.length() as usize;
    if length > maximum {
        return Err(error("E_LIMIT"));
    }
    let mut owned = Zeroizing::new(vec![0; length]);
    array.copy_to(&mut owned);
    Ok(owned)
}

pub fn optional(value: &JsValue, maximum: usize) -> Result<Option<Zeroizing<Vec<u8>>>> {
    if value.is_null() || value.is_undefined() {
        Ok(None)
    } else {
        bytes(value, maximum).map(Some)
    }
}

pub fn keys(value: &JsValue) -> Result<Zeroizing<Vec<Vec<u8>>>> {
    if !Array::is_array(value) {
        return Err(error("E_INVALID_ARGUMENT"));
    }
    let array = value
        .dyn_ref::<Array>()
        .ok_or_else(|| error("E_INVALID_ARGUMENT"))?;
    if array.length() as usize > gen_cypher::GenCypher::SUBKEYS_MAX {
        return Err(error("E_LIMIT"));
    }
    let mut output = Zeroizing::new(Vec::with_capacity(array.length() as usize));
    for item in array.iter() {
        let mut key = bytes(&item, 64)?;
        if !matches!(key.len(), 32 | 64) {
            return Err(error("E_INVALID_ARGUMENT"));
        }
        output.push(std::mem::take(&mut *key));
    }
    Ok(output)
}

pub fn as_slice(value: &Option<Zeroizing<Vec<u8>>>) -> Option<&[u8]> {
    value.as_ref().map(|bytes| bytes.as_slice())
}

// Copy results into independent JS storage before clearing Rust storage. Never
// return a view of linear memory, including for successfully decoded plaintext.
pub fn output(value: Vec<u8>) -> Uint8Array {
    let value = Zeroizing::new(value);
    Uint8Array::from(value.as_slice())
}

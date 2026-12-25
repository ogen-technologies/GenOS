//! Byte-oriented web boundary. All cryptographic work stays in gen-cypher.

mod boundary;
mod cipher;
mod vault;

pub use cipher::WasmCipher;
pub use vault::WasmVault;

#[wasm_bindgen::prelude::wasm_bindgen(js_name = abiVersion)]
pub fn abi_version() -> u32 {
    3
}

#[wasm_bindgen::prelude::wasm_bindgen(js_name = suiteId)]
pub fn suite_id() -> u32 {
    u32::from(gen_cypher::SUITE_ID)
}

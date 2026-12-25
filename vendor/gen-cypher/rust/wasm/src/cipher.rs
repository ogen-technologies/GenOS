use std::io::Cursor;

use gen_cypher::{DecodeFormat, FileCipher, FileOptions, GenCypher, SymmetricOptions};
use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

use crate::boundary::{
    self, MAX_BYTES, MAX_CONTEXT, MAX_FILE_OUTPUT, Result, as_slice, core_error, error,
};

#[wasm_bindgen]
pub struct WasmCipher {
    inner: Option<GenCypher>,
}

impl WasmCipher {
    pub(crate) fn from_core(inner: GenCypher) -> Self {
        Self { inner: Some(inner) }
    }

    fn live(&self) -> Result<&GenCypher> {
        self.inner.as_ref().ok_or_else(|| error("E_CLOSED"))
    }
}

#[wasm_bindgen]
impl WasmCipher {
    #[wasm_bindgen(constructor)]
    pub fn new(
        master: JsValue,
        subkeys: JsValue,
        salt: JsValue,
        pepper: JsValue,
        aad_static: JsValue,
    ) -> Result<WasmCipher> {
        let master = boundary::bytes(&master, 64)?;
        let subkeys = boundary::keys(&subkeys)?;
        let salt = boundary::optional(&salt, 32)?;
        let pepper = boundary::optional(&pepper, MAX_CONTEXT)?;
        let aad_static = boundary::optional(&aad_static, MAX_CONTEXT)?;
        let refs: Vec<&[u8]> = subkeys.iter().map(Vec::as_slice).collect();
        GenCypher::new(
            &master,
            &refs,
            SymmetricOptions {
                salt: as_slice(&salt),
                pepper: as_slice(&pepper),
                aad_static: as_slice(&aad_static),
            },
        )
        .map(Self::from_core)
        .map_err(core_error)
    }

    #[wasm_bindgen(getter, js_name = cipherWidth)]
    pub fn cipher_width(&self) -> Result<usize> {
        Ok(self.live()?.cipher_width())
    }

    #[wasm_bindgen(getter, js_name = subkeyCount)]
    pub fn subkey_count(&self) -> Result<usize> {
        Ok(self.live()?.subkey_count())
    }

    pub fn destroy(&mut self) {
        self.inner.take();
    }

    pub fn encode(&self, input: JsValue, aad: JsValue) -> Result<Uint8Array> {
        let cipher = self.live()?;
        let input = boundary::bytes(&input, MAX_BYTES)?;
        let aad = boundary::optional(&aad, MAX_CONTEXT)?;
        cipher
            .encode(&input, as_slice(&aad))
            .map(boundary::output)
            .map_err(core_error)
    }

    pub fn decode(&self, input: JsValue, aad: JsValue) -> Result<Uint8Array> {
        let cipher = self.live()?;
        let input = boundary::bytes(&input, MAX_BYTES)?;
        let aad = boundary::optional(&aad, MAX_CONTEXT)?;
        cipher
            .decode(&input, as_slice(&aad))
            .map(boundary::output)
            .map_err(core_error)
    }

    #[wasm_bindgen(js_name = encodeFile)]
    pub fn encode_file(
        &self,
        input: JsValue,
        aad: JsValue,
        chunk_size: u32,
        max_output_bytes: u32,
    ) -> Result<Uint8Array> {
        let cipher = self.live()?;
        let input = boundary::bytes(&input, MAX_BYTES)?;
        let aad = boundary::optional(&aad, FileCipher::MAX_FILE_AAD_LEN)?;
        if max_output_bytes == 0 || max_output_bytes as usize > MAX_FILE_OUTPUT {
            return Err(error("E_LIMIT"));
        }
        let mut output = Zeroizing::new(Vec::new());
        FileCipher::new(cipher)
            .encode_v3(
                &mut Cursor::new(input.as_slice()),
                &mut *output,
                input.len() as u64,
                FileOptions {
                    chunk_size: chunk_size as usize,
                    aad: as_slice(&aad),
                    max_output_bytes: u64::from(max_output_bytes),
                    decode_format: DecodeFormat::V3,
                },
            )
            .map_err(core_error)?;
        Ok(Uint8Array::from(output.as_slice()))
    }

    #[wasm_bindgen(js_name = decodeFile)]
    pub fn decode_file(
        &self,
        input: JsValue,
        aad: JsValue,
        max_output_bytes: u32,
    ) -> Result<Uint8Array> {
        let cipher = self.live()?;
        let input = boundary::bytes(&input, MAX_FILE_OUTPUT)?;
        let aad = boundary::optional(&aad, FileCipher::MAX_FILE_AAD_LEN)?;
        if max_output_bytes == 0 || max_output_bytes as usize > MAX_BYTES {
            return Err(error("E_LIMIT"));
        }
        let mut output = Zeroizing::new(Vec::new());
        // Withhold all plaintext until final XGF3 validation. On any failure,
        // including a trailing record or truncation, Zeroizing erases it.
        FileCipher::new(cipher)
            .decode_v3(
                &mut Cursor::new(input.as_slice()),
                &mut *output,
                FileOptions {
                    max_output_bytes: u64::from(max_output_bytes),
                    aad: as_slice(&aad),
                    ..FileOptions::default()
                },
            )
            .map_err(core_error)?;
        Ok(Uint8Array::from(output.as_slice()))
    }
}

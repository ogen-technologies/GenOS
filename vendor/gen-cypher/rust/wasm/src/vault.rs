use gen_cypher::{
    SymmetricOptions,
    vault::{Handle, Usage, Vault, VaultError},
};
use js_sys::{Array, BigInt, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::{
    WasmCipher,
    boundary::{self, MAX_BYTES, MAX_CONTEXT, Result, as_slice, error},
};

fn fail(value: VaultError) -> JsValue {
    error(&value.to_string())
}
fn usage(value: u8) -> Result<Usage> {
    Usage::from_id(value).map_err(fail)
}

fn handles(value: &JsValue) -> Result<Vec<Handle>> {
    if !Array::is_array(value) {
        return Err(error("E_INVALID_ARGUMENT"));
    }
    let array = value
        .dyn_ref::<Array>()
        .ok_or_else(|| error("E_INVALID_ARGUMENT"))?;
    if array.length() == 0 || array.length() > 16 {
        return Err(error("E_LIMIT"));
    }
    array
        .iter()
        .map(|id| {
            if !id.is_bigint() {
                return Err(error("E_INVALID_ARGUMENT"));
            }
            let id = u64::try_from(id).map_err(|_| error("E_INVALID_ARGUMENT"))?;
            Ok(Handle::from_id(id))
        })
        .collect()
}

#[wasm_bindgen]
pub struct WasmVault {
    inner: Option<Vault>,
}

impl WasmVault {
    fn live(&self) -> Result<&Vault> {
        self.inner.as_ref().ok_or_else(|| error("E_CLOSED"))
    }
    fn live_mut(&mut self) -> Result<&mut Vault> {
        self.inner.as_mut().ok_or_else(|| error("E_CLOSED"))
    }
}

impl Default for WasmVault {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl WasmVault {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WasmVault {
        Self {
            inner: Some(Vault::default()),
        }
    }

    pub fn destroy(&mut self) {
        self.inner.take();
    }

    #[wasm_bindgen(js_name = destroyHandle)]
    pub fn destroy_handle(&mut self, id: u64) -> Result<()> {
        self.live_mut()?.destroy(Handle::from_id(id)).map_err(fail)
    }

    pub fn generate(&mut self, kind: u8) -> Result<u64> {
        self.live_mut()?
            .generate(usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = importSecret)]
    pub fn import_secret(&mut self, kind: u8, input: JsValue) -> Result<u64> {
        let mut input = boundary::bytes(&input, 64)?;
        self.live_mut()?
            .import_secret(usage(kind)?, &mut input)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = importRecoveryKey)]
    pub fn import_recovery_key(&mut self, input: JsValue) -> Result<u64> {
        let input = boundary::bytes(&input, 32)?;
        self.live_mut()?
            .import_recovery_key(&input)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = publicKey)]
    pub fn public_key(&self, id: u64, kind: u8) -> Result<Uint8Array> {
        self.live()?
            .public_key(Handle::from_id(id), usage(kind)?)
            .map(boundary::output)
            .map_err(fail)
    }

    pub fn encapsulate(&mut self, public_key: JsValue) -> Result<Array> {
        let key = boundary::bytes(&public_key, 1184)?;
        let (ciphertext, secret) = self.live_mut()?.encapsulate(&key).map_err(fail)?;
        let output = Array::new();
        output.push(&boundary::output(ciphertext));
        output.push(&BigInt::from(secret.id()));
        Ok(output)
    }

    pub fn decapsulate(&mut self, id: u64, ciphertext: JsValue) -> Result<u64> {
        let ciphertext = boundary::bytes(&ciphertext, 1088)?;
        self.live_mut()?
            .decapsulate(Handle::from_id(id), &ciphertext)
            .map(Handle::id)
            .map_err(fail)
    }

    pub fn sign(&self, id: u64, message: JsValue, context: JsValue) -> Result<Uint8Array> {
        let message = boundary::bytes(&message, MAX_BYTES)?;
        let context = boundary::bytes(&context, 255)?;
        self.live()?
            .sign(Handle::from_id(id), &message, &context)
            .map(boundary::output)
            .map_err(fail)
    }

    pub fn verify(
        &self,
        public_key: JsValue,
        message: JsValue,
        context: JsValue,
        signature: JsValue,
    ) -> Result<bool> {
        self.live()?;
        let key = boundary::bytes(&public_key, 1952)?;
        let message = boundary::bytes(&message, MAX_BYTES)?;
        let context = boundary::bytes(&context, 255)?;
        let signature = boundary::bytes(&signature, 3309)?;
        Vault::verify(&key, &message, &context, &signature).map_err(fail)
    }

    #[wasm_bindgen(js_name = hkdfSha3_512)]
    pub fn hkdf_sha3_512(
        &mut self,
        ids: JsValue,
        salt: JsValue,
        info: JsValue,
        kind: u8,
    ) -> Result<u64> {
        let ids = handles(&ids)?;
        let salt = boundary::bytes(&salt, MAX_CONTEXT)?;
        let info = boundary::bytes(&info, MAX_CONTEXT)?;
        self.live_mut()?
            .hkdf_sha3_512(&ids, &salt, &info, usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    pub fn kmac256(
        &mut self,
        ids: JsValue,
        message: JsValue,
        customization: JsValue,
        kind: u8,
    ) -> Result<u64> {
        let ids = handles(&ids)?;
        let message = boundary::bytes(&message, MAX_CONTEXT)?;
        let customization = boundary::bytes(&customization, MAX_CONTEXT)?;
        self.live_mut()?
            .kmac256(&ids, &message, &customization, usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = blake3DeriveKey)]
    pub fn blake3_derive_key(&mut self, ids: JsValue, context: JsValue, kind: u8) -> Result<u64> {
        let ids = handles(&ids)?;
        let context = boundary::bytes(&context, MAX_CONTEXT)?;
        let context = std::str::from_utf8(&context).map_err(|_| error("E_INVALID_ARGUMENT"))?;
        self.live_mut()?
            .blake3_derive_key(&ids, context, usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = bindUsage)]
    pub fn bind_usage(&mut self, id: u64, kind: u8) -> Result<u64> {
        self.live_mut()?
            .bind_usage(Handle::from_id(id), usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = openCipher)]
    pub fn open_cipher(
        &self,
        id: u64,
        salt: JsValue,
        pepper: JsValue,
        aad_static: JsValue,
    ) -> Result<WasmCipher> {
        let salt = boundary::optional(&salt, 32)?;
        let pepper = boundary::optional(&pepper, MAX_CONTEXT)?;
        let aad_static = boundary::optional(&aad_static, MAX_CONTEXT)?;
        self.live()?
            .xgen(
                Handle::from_id(id),
                SymmetricOptions {
                    salt: as_slice(&salt),
                    pepper: as_slice(&pepper),
                    aad_static: as_slice(&aad_static),
                },
            )
            .map(WasmCipher::from_core)
            .map_err(fail)
    }

    pub fn seal(&self, id: u64, sealing_key: u64, aad: JsValue) -> Result<Uint8Array> {
        let aad = boundary::bytes(&aad, MAX_CONTEXT)?;
        self.live()?
            .seal(Handle::from_id(id), Handle::from_id(sealing_key), &aad)
            .map(boundary::output)
            .map_err(fail)
    }

    pub fn unseal(
        &mut self,
        blob: JsValue,
        sealing_key: u64,
        kind: u8,
        aad: JsValue,
    ) -> Result<u64> {
        let blob = boundary::bytes(&blob, 112)?;
        let aad = boundary::bytes(&aad, MAX_CONTEXT)?;
        self.live_mut()?
            .unseal(&blob, Handle::from_id(sealing_key), &aad, usage(kind)?)
            .map(Handle::id)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = macTag)]
    pub fn mac_tag(
        &self,
        id: u64,
        message: JsValue,
        customization: JsValue,
        length: u32,
    ) -> Result<Uint8Array> {
        let message = boundary::bytes(&message, MAX_BYTES)?;
        let customization = boundary::bytes(&customization, MAX_CONTEXT)?;
        self.live()?
            .mac_tag(
                Handle::from_id(id),
                &message,
                &customization,
                length as usize,
            )
            .map(boundary::output)
            .map_err(fail)
    }

    #[wasm_bindgen(js_name = verifyMac)]
    pub fn verify_mac(
        &self,
        id: u64,
        message: JsValue,
        customization: JsValue,
        tag: JsValue,
    ) -> Result<bool> {
        let message = boundary::bytes(&message, MAX_BYTES)?;
        let customization = boundary::bytes(&customization, MAX_CONTEXT)?;
        let tag = boundary::bytes(&tag, 128)?;
        self.live()?
            .verify_mac(Handle::from_id(id), &message, &customization, &tag)
            .map_err(fail)
    }
}

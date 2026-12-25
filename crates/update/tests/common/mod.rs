#![allow(dead_code)]
use gen_crypto::{Handle, Usage, Vault};
use gen_update::{
    Release, SIGNING_CONTEXT, hex,
    metadata::{Checkpoint, Target, TrustedRoot, canonical, verify},
    sha256,
};
use serde_json::{Value, json};
pub struct Fixture {
    pub vault: Vault,
    pub handles: Vec<Handle>,
    pub ids: Vec<String>,
    pub root: Value,
    pub timestamp: Value,
    pub snapshot: Value,
    pub targets: Value,
    signed: std::cell::RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
}
pub fn release(sequence: u64) -> Release {
    Release {
        schema: 1,
        os_version: format!("0.{}.0", sequence),
        sequence,
        device: "qemu-virt".into(),
        variant: "gic2".into(),
        architecture: "aarch64".into(),
        bsp_revision: "1".into(),
        source_sha256: "a".repeat(64),
        configuration_sha256: "b".repeat(64),
        toolchain_sha256: "c".repeat(64),
        firmware_sha256: vec![],
        data_schema: 1,
        rollback_data_schema: 1,
        provisioning_abi: 1,
        scope: "target".into(),
    }
}
impl Fixture {
    pub fn new(payload: &[u8]) -> Self {
        let mut vault = Vault::default();
        let mut handles = vec![];
        let mut ids = vec![];
        let mut keys = serde_json::Map::new();
        for _ in 0..5 {
            let handle = vault.generate(Usage::MlDsa65Private).unwrap();
            let public = vault.public_key(handle, Usage::MlDsa65Private).unwrap();
            let key = json!({"keytype":"ml-dsa-65","scheme":"ogen-gen-cypher-7-ml-dsa-65","keyval":{"public":hex(&public)}});
            let id = hex(&sha256(&canonical(&key).unwrap()));
            keys.insert(id.clone(), key);
            ids.push(id);
            handles.push(handle);
        }
        let root = json!({"_type":"root","spec_version":"1.0.37","version":1,"expires":"2030-01-01T00:00:00Z",
            "consistent_snapshot":true,"keys":keys,"roles":{
                "root":{"keyids":ids[..3],"threshold":2},"targets":{"keyids":[ids[3]],"threshold":1},
                "snapshot":{"keyids":[ids[4]],"threshold":1},"timestamp":{"keyids":[ids[4]],"threshold":1}}});
        let targets = json!({"_type":"targets","spec_version":"1.0.37","version":1,"expires":"2030-01-01T00:00:00Z",
            "targets":{"qemu-virt/gic2":{"length":payload.len(),"hashes":{"sha256":hex(&sha256(payload))},"custom":{"ogen":release(2)}}}});
        let mut f = Self {
            vault,
            handles,
            ids,
            root,
            timestamp: Value::Null,
            snapshot: Value::Null,
            targets,
            signed: std::cell::RefCell::new(std::collections::BTreeMap::new()),
        };
        f.relink();
        f
    }
    pub fn signed(&self, value: &Value, signers: &[usize]) -> Vec<u8> {
        let message = canonical(value).unwrap();
        let cache_key = format!("{}:{:?}", hex(&sha256(&message)), signers);
        if let Some(bytes) = self.signed.borrow().get(&cache_key) {
            return bytes.clone();
        }
        let signatures:Vec<_>=signers.iter().map(|&i|json!({"keyid":self.ids[i],"sig":hex(&self.vault.sign(self.handles[i],&message,SIGNING_CONTEXT).unwrap())})).collect();
        let result = canonical(&json!({"signed":value,"signatures":signatures})).unwrap();
        self.signed.borrow_mut().insert(cache_key, result.clone());
        result
    }
    pub fn relink(&mut self) {
        let target = self.signed(&self.targets, &[3]);
        self.snapshot = json!({"_type":"snapshot","spec_version":"1.0.37","version":1,"expires":"2030-01-01T00:00:00Z",
            "meta":{"targets.json":{"version":1,"length":target.len(),"hashes":{"sha256":hex(&sha256(&target))}}}});
        let snapshot = self.signed(&self.snapshot, &[4]);
        self.timestamp = json!({"_type":"timestamp","spec_version":"1.0.37","version":1,"expires":"2030-01-01T00:00:00Z",
            "meta":{"snapshot.json":{"version":1,"length":snapshot.len(),"hashes":{"sha256":hex(&sha256(&snapshot))}}}});
    }
    pub fn trust(&self) -> TrustedRoot {
        let bytes = self.signed(&self.root, &[0, 1]);
        TrustedRoot::bootstrap(&bytes, sha256(&bytes)).unwrap()
    }
    pub fn target(&self) -> (Target, Checkpoint) {
        verify(
            &self.trust(),
            &self.signed(&self.timestamp, &[4]),
            &self.signed(&self.snapshot, &[4]),
            &self.signed(&self.targets, &[3]),
            &Checkpoint::default(),
            1_800_000_000,
            "qemu-virt/gic2",
        )
        .unwrap()
    }
}

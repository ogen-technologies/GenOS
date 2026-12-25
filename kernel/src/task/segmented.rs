//! ABI 6 scene staging; no allocation, I/O or pixels inside the syscall.
use super::*;
use gen_app_contract::scene::segmented::{BEGIN_BYTES, Begin, Owner, Segment};
impl Context {
    pub(super) fn validate_scene(&self, shell: &Shell, scene: &AppScene) -> Result<(), i64> {
        if scene.viewport.is_some_and(|v| Some(v) != self.viewport) {
            return Err(ESTALE);
        }
        let record = self
            .instance
            .and_then(|i| shell.applications().validate_instance(i).ok())
            .ok_or(EACCES)?;
        for node in scene.nodes.iter().flatten() {
            match node.kind {
                gen_app_contract::scene::NodeKind::Vector
                    if record.manifest.abi < 4
                        || record.manifest.integration.as_ref().is_none_or(|i| {
                            !i.vectors.iter().any(|v| v.id.get() == node.style_value())
                        }) =>
                {
                    return Err(EACCES);
                }
                gen_app_contract::scene::NodeKind::Canvas
                | gen_app_contract::scene::NodeKind::Command
                    if record.manifest.abi < gen_app_contract::PROJECT_ABI_VERSION =>
                {
                    return Err(EACCES);
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn segment_owner(&self, shell: &Shell) -> Result<Owner, i64> {
        let instance = self.instance.ok_or(EACCES)?;
        let record = shell
            .applications()
            .validate_instance(instance)
            .map_err(|_| EACCES)?;
        if record.manifest.abi < gen_app_contract::PROJECT_ABI_VERSION {
            return Err(EACCES);
        }
        Ok(Owner {
            application: record.id,
            instance: instance.generation,
            epoch: self.epoch,
        })
    }
    pub(super) fn segmented_syscall(
        &mut self,
        number: u64,
        a: u64,
        b: u64,
        c: u64,
        shell: &Shell,
        image: &Image,
    ) -> i64 {
        let owner = match self.segment_owner(shell) {
            Ok(owner) => owner,
            Err(error) => return error,
        };
        if self.scene.is_some() {
            return EINVAL;
        }
        let result = match number {
            SCENE_BEGIN => {
                if b != BEGIN_BYTES as u64 || c != 0 {
                    return EINVAL;
                }
                if !image.permits(a as usize, BEGIN_BYTES, false) {
                    return EFAULT;
                }
                let mut bytes = zeroize::Zeroizing::new([0; BEGIN_BYTES]);
                // SAFETY: exact bounded user-readable range checked above.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), BEGIN_BYTES);
                }
                let begin = match Begin::decode(&bytes[..]) {
                    Ok(v) => v,
                    Err(_) => return EINVAL,
                };
                self.segments
                    .as_mut()
                    .ok_or(gen_app_contract::AppError::Denied)
                    .and_then(|s| s.begin(owner, begin))
            }
            SCENE_SEGMENT => {
                let tag = match Segment::from_tag(c) {
                    Ok(t) => t,
                    Err(_) => return EINVAL,
                };
                if b == 0 || b > SCENE_BYTES as u64 {
                    return EINVAL;
                }
                if !image.permits(a as usize, b as usize, false) {
                    return EFAULT;
                }
                let mut bytes = zeroize::Zeroizing::new([0; SCENE_BYTES]);
                // SAFETY: exact user-readable range and 4 KiB limit checked above.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                let mut scene = match AppScene::decode(&bytes[..b as usize]) {
                    Ok(s) => s,
                    Err(_) => return EINVAL,
                };
                if let Err(error) = self.validate_scene(shell, &scene) {
                    scene.clear();
                    return error;
                }
                if let Some(assembler) = self.segments.as_mut() {
                    assembler.segment(owner, tag, scene)
                } else {
                    scene.clear();
                    Err(gen_app_contract::AppError::Denied)
                }
            }
            SCENE_COMMIT => {
                if b != 0 || c != 0 || self.scene_set.is_some() {
                    return EINVAL;
                }
                match self
                    .segments
                    .as_mut()
                    .ok_or(gen_app_contract::AppError::Denied)
                    .and_then(|s| s.commit(owner, a))
                {
                    Ok(set) => {
                        self.scene_set = Some(set);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            SCENE_ABORT => {
                if b != 0 || c != 0 {
                    return EINVAL;
                }
                self.segments
                    .as_mut()
                    .ok_or(gen_app_contract::AppError::Denied)
                    .and_then(|s| s.abort(owner, a))
            }
            _ => return ENOSYS,
        };
        match result {
            Ok(()) => 0,
            Err(gen_app_contract::AppError::StaleInstance) => ESTALE,
            Err(gen_app_contract::AppError::Busy) => EBUSY,
            Err(gen_app_contract::AppError::Denied) => EACCES,
            Err(_) => EINVAL,
        }
    }
}

//! Immutable loaded geometry, charged once even when shared by scene snapshots.
use crate::{Document, Error, cache::GEOMETRY_BYTES};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};
static USED: AtomicUsize = AtomicUsize::new(0);
pub struct Resource {
    document: Document,
    charged: usize,
}
impl Resource {
    pub fn load(bytes: &[u8]) -> Result<Arc<Self>, Error> {
        if bytes.len() > crate::COMPILED_LIMIT {
            return Err(Error::Capacity);
        }
        // Reserve before decoding. The wire payload bounds all edge/stop data;
        // explicit maxima bound Vec/enum overhead, including morph key headers.
        let reserved = bytes.len() * 2
            + crate::PATH_LIMIT * 3 * core::mem::size_of::<crate::Command>()
            + crate::PATH_LIMIT * core::mem::size_of::<crate::Path>()
            + crate::TRACK_LIMIT
                * (core::mem::size_of::<crate::animation::Track>()
                    + crate::KEY_LIMIT * core::mem::size_of::<crate::animation::Key>())
            + core::mem::size_of::<Resource>()
            + 2 * core::mem::size_of::<usize>();
        USED.fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
            used.checked_add(reserved).filter(|v| *v <= GEOMETRY_BYTES)
        })
        .map_err(|_| Error::Capacity)?;
        let document = match crate::decode(bytes) {
            Ok(d) => d,
            Err(e) => {
                USED.fetch_sub(reserved, Ordering::AcqRel);
                return Err(e);
            }
        };
        let charged = document.memory_bytes() + core::mem::size_of::<usize>() * 3;
        if charged > reserved {
            USED.fetch_sub(reserved, Ordering::AcqRel);
            return Err(Error::Capacity);
        }
        USED.fetch_sub(reserved - charged, Ordering::AcqRel);
        Ok(Arc::new(Self { document, charged }))
    }
    pub fn document(&self) -> &Document {
        &self.document
    }
    pub fn allocated_bytes() -> usize {
        USED.load(Ordering::Acquire)
    }
}
impl Drop for Resource {
    fn drop(&mut self) {
        USED.fetch_sub(self.charged, Ordering::AcqRel);
    }
}

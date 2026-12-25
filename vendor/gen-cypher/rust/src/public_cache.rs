//! Public immutable tables only. No key, nonce or message enters these caches.
use alloc::boxed::Box;
use core::ops::Deref;
pub(crate) struct OnceLock<T>(once_cell::race::OnceBox<T>);
impl<T> OnceLock<T> {
    pub const fn new() -> Self {
        Self(once_cell::race::OnceBox::new())
    }
    pub fn get_or_init(&self, init: impl FnOnce() -> T) -> &T {
        self.0.get_or_init(|| Box::new(init()))
    }
}
pub(crate) struct LazyLock<T> {
    cell: OnceLock<T>,
    init: fn() -> T,
}
impl<T> LazyLock<T> {
    pub const fn new(init: fn() -> T) -> Self {
        Self {
            cell: OnceLock::new(),
            init,
        }
    }
}
impl<T> Deref for LazyLock<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.cell.get_or_init(self.init)
    }
}

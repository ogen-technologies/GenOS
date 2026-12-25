//! Public geometry and request fences, independent of the four ELF residents.
//! No application text, pixels or authority is stored in this table.
use gen_app_contract::{APP_CAPACITY, AppError, AppInstanceId, scene::ViewportMetrics};

#[derive(Clone, Copy)]
struct Entry {
    instance: AppInstanceId,
    request: u64,
    viewport: Option<ViewportMetrics>,
    scroll_offset: u32,
}
pub struct Presentations {
    entries: [Option<Entry>; APP_CAPACITY],
}
impl Default for Presentations {
    fn default() -> Self {
        Self {
            entries: [None; APP_CAPACITY],
        }
    }
}
impl Presentations {
    pub fn clear(&mut self) {
        self.entries.fill(None);
    }
    pub fn retire(&mut self, instance: AppInstanceId) {
        let slot = &mut self.entries[instance.subject.index()];
        if slot.is_some_and(|entry| entry.instance == instance) {
            *slot = None;
        }
    }
    pub fn admit(&mut self, instance: AppInstanceId, request: u64) -> Result<(), AppError> {
        if request == 0 {
            return Err(AppError::Invalid);
        }
        let slot = &mut self.entries[instance.subject.index()];
        if slot.is_some_and(|entry| entry.request > request) {
            return Err(AppError::StaleInstance);
        }
        let viewport = slot
            .filter(|entry| entry.instance == instance)
            .and_then(|e| e.viewport);
        let scroll_offset = slot
            .filter(|entry| entry.instance == instance)
            .map_or(0, |e| e.scroll_offset);
        *slot = Some(Entry {
            instance,
            request,
            viewport,
            scroll_offset,
        });
        Ok(())
    }
    pub fn request(&self, instance: AppInstanceId) -> Option<u64> {
        self.entries[instance.subject.index()]
            .filter(|entry| entry.instance == instance)
            .map(|entry| entry.request)
    }
    pub fn viewport(&self, instance: AppInstanceId) -> Option<ViewportMetrics> {
        self.entries[instance.subject.index()]
            .filter(|entry| entry.instance == instance)
            .and_then(|entry| entry.viewport)
    }
    pub fn scroll_offset(&self, instance: AppInstanceId) -> u32 {
        self.entries[instance.subject.index()]
            .filter(|e| e.instance == instance)
            .map_or(0, |e| e.scroll_offset)
    }
    pub fn scroll(
        &mut self,
        instance: AppInstanceId,
        request: u64,
        offset: u32,
    ) -> Result<(), AppError> {
        if offset > i32::MAX as u32 {
            return Err(AppError::Invalid);
        }
        let entry = self.entries[instance.subject.index()]
            .as_mut()
            .ok_or(AppError::StaleInstance)?;
        if entry.instance != instance || entry.request != request || entry.viewport.is_none() {
            return Err(AppError::StaleInstance);
        }
        entry.scroll_offset = offset;
        Ok(())
    }
    pub fn update(
        &mut self,
        instance: AppInstanceId,
        request: u64,
        viewport: ViewportMetrics,
    ) -> Result<(), AppError> {
        viewport.validate()?;
        let entry = self.entries[instance.subject.index()]
            .as_mut()
            .ok_or(AppError::StaleInstance)?;
        if entry.instance != instance
            || entry.request != request
            || entry
                .viewport
                .is_some_and(|old| viewport != old && viewport.revision <= old.revision)
        {
            return Err(AppError::StaleInstance);
        }
        entry.viewport = Some(viewport);
        Ok(())
    }
}

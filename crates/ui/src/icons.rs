//! Original monochrome SVG family. Prepared once on the host; one GPU glyph per icon.
use crate::Canvas;
use gen_policy::Resource;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Icon {
    Power,
    Search,
    Call,
    Message,
    Check,
    Send,
    Shift,
    Backspace,
    Down,
    Cloud,
    Refresh,
    Plus,
    Star,
    Sun,
    Grid,
    Back,
    Trash,
    Home,
    Shield,
    Activity,
    Settings,
    Lock,
    Arrow,
    Close,
    Compass,
    Camera,
    Note,
    Pin,
    Mic,
    Wifi,
    Bluetooth,
    People,
    Folder,
    Clipboard,
    Share,
    Motion,
    Leaf,
    Usb,
    Terminal,
}
pub fn resource_icon(r: Resource) -> Icon {
    match r {
        Resource::LocationApproximate | Resource::LocationPrecise => Icon::Pin,
        Resource::CameraFront | Resource::CameraRear => Icon::Camera,
        Resource::Microphone => Icon::Mic,
        Resource::Wifi | Resource::Cellular => Icon::Wifi,
        Resource::Bluetooth => Icon::Bluetooth,
        Resource::Contacts => Icon::People,
        Resource::FilesRead | Resource::FilesWrite => Icon::Folder,
        Resource::ClipboardRead | Resource::ClipboardWrite => Icon::Clipboard,
        Resource::DataShare => Icon::Share,
        Resource::Motion => Icon::Motion,
        Resource::Usb => Icon::Usb,
        Resource::Internet => Icon::Cloud,
        Resource::Calls => Icon::Call,
        Resource::CallHistory => Icon::Activity,
        Resource::MessagesRead => Icon::Message,
        Resource::MessagesSend => Icon::Send,
        Resource::Notifications => Icon::Message,
    }
}
mod masks {
    include!("../assets/icons/system/masks.rs");
}
const ALPHA: &[u8] = include_bytes!("../assets/icons/system/masks.a8");
pub fn draw(c: &mut Canvas<'_>, icon: Icon, x: i32, y: i32, size: i32, color: u32) {
    if !(1..=256).contains(&size) {
        return;
    }
    let index = masks::SIZES
        .partition_point(|&s| s < size as usize)
        .min(masks::SIZES.len() - 1);
    let source = masks::SIZES[index];
    let offset = masks::OFFSETS[icon as usize][index];
    c.vector_mask(
        crate::Rect::new(x, y, size, size),
        &ALPHA[offset..offset + source * source],
        source,
        masks::GLYPH_BASE + icon as usize,
        color,
    );
}

#[cfg(test)]
mod tests;

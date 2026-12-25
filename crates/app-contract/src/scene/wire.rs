//! Versioned, bounded wire format; no Rust layout is exposed across EL0/EL1.
use super::*;
const MAGIC: &[u8; 4] = b"OGSC";
pub const EVENT_BYTES: usize = 104;
struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}
impl Writer<'_> {
    fn bytes(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        let end = self.at.checked_add(bytes.len()).ok_or(AppError::Capacity)?;
        self.out
            .get_mut(self.at..end)
            .ok_or(AppError::Capacity)?
            .copy_from_slice(bytes);
        self.at = end;
        Ok(())
    }
    fn byte(&mut self, value: u8) -> Result<(), AppError> {
        self.bytes(&[value])
    }
    fn word(&mut self, value: u16) -> Result<(), AppError> {
        self.bytes(&value.to_le_bytes())
    }
    fn text<const N: usize>(&mut self, text: Text<N>) -> Result<(), AppError> {
        let bytes = text.as_str().as_bytes();
        self.byte(bytes.len() as u8)?;
        self.bytes(bytes)
    }
    fn viewport(&mut self, v: ViewportMetrics) -> Result<(), AppError> {
        v.validate()?;
        for value in [
            v.width,
            v.height,
            v.insets.top,
            v.insets.right,
            v.insets.bottom,
            v.insets.left,
            v.scale_milli,
            v.text_scale_milli,
        ] {
            self.word(value)?;
        }
        self.bytes(&v.revision.to_le_bytes())
    }
}
struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Result<&'a [u8], AppError> {
        let end = self.at.checked_add(len).ok_or(AppError::Invalid)?;
        let data = self.input.get(self.at..end).ok_or(AppError::Invalid)?;
        self.at = end;
        Ok(data)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.bytes(1)?[0])
    }
    fn word(&mut self) -> Result<u16, AppError> {
        Ok(u16::from_le_bytes(
            self.bytes(2)?.try_into().map_err(|_| AppError::Invalid)?,
        ))
    }
    fn text<const N: usize>(&mut self) -> Result<Text<N>, AppError> {
        let length = self.byte()? as usize;
        Text::new(core::str::from_utf8(self.bytes(length)?).map_err(|_| AppError::Invalid)?)
    }
    fn finish(self) -> Result<(), AppError> {
        if self.at == self.input.len() {
            Ok(())
        } else {
            Err(AppError::Invalid)
        }
    }
    fn viewport(&mut self) -> Result<ViewportMetrics, AppError> {
        let value = ViewportMetrics {
            width: self.word()?,
            height: self.word()?,
            insets: Insets {
                top: self.word()?,
                right: self.word()?,
                bottom: self.word()?,
                left: self.word()?,
            },
            scale_milli: self.word()?,
            text_scale_milli: self.word()?,
            revision: u32::from_le_bytes(self.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?),
        };
        value.validate()?;
        Ok(value)
    }
}
impl AppScene {
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        self.validate()?;
        let mut w = Writer { out, at: 0 };
        w.bytes(MAGIC)?;
        let version = if self
            .nodes
            .iter()
            .flatten()
            .any(|n| matches!(n.kind, NodeKind::Canvas | NodeKind::Command))
        {
            8
        } else if self.viewport.is_some() {
            7
        } else if self
            .nodes
            .iter()
            .flatten()
            .any(|n| n.kind == NodeKind::Vector)
            || self.animations.iter().any(Option::is_some)
        {
            6
        } else if self.navigation.route != 0 {
            5
        } else if self.chrome.can_go_back {
            4
        } else if self.chrome != ViewChrome::default() {
            3
        } else if self.nodes.iter().flatten().any(|n| n.kind.extended()) {
            2
        } else {
            1
        };
        w.byte(version)?;
        if let Some(viewport) = self.viewport {
            w.viewport(viewport)?;
            w.byte(u8::from(self.scroll.is_some()))?;
            if let Some(scroll) = self.scroll {
                w.bytes(&scroll.offset.to_le_bytes())?;
                w.bytes(&scroll.content_height.to_le_bytes())?;
                w.bytes(&scroll.window_start.to_le_bytes())?;
            }
        }
        if version >= 3 {
            w.byte(self.chrome.bits())?;
        }
        if version >= 5 {
            w.word(self.navigation.route)?;
            w.word(self.navigation.parent)?;
            w.byte(self.navigation.change as u8)?;
        }
        w.text(self.title)?;
        w.byte(self.nodes.iter().flatten().count() as u8)?;
        for node in self.nodes.iter().flatten() {
            w.word(node.id)?;
            w.byte(node.kind as u8)?;
            for n in [node.x, node.y, node.width, node.height, node.value] {
                w.word(n)?;
            }
            w.text(node.text)?;
        }
        if version >= 6 {
            w.byte(self.animations.iter().flatten().count() as u8)?;
            for a in self.animations.iter().flatten() {
                use crate::vector::Control;
                w.word(a.node)?;
                w.word(a.generation)?;
                let (kind, time) = match a.control {
                    Control::Play => (0, 0),
                    Control::Pause => (1, 0),
                    Control::Resume => (2, 0),
                    Control::Seek(t) => (3, t),
                    Control::Stop => (4, 0),
                };
                w.byte(kind)?;
                w.bytes(&u32::to_le_bytes(time))?;
            }
        }
        Ok(w.at)
    }
    pub fn decode(input: &[u8]) -> Result<Self, AppError> {
        if input.len() > SCENE_BYTES {
            return Err(AppError::Capacity);
        }
        let mut r = Reader { input, at: 0 };
        if r.bytes(4)? != MAGIC {
            return Err(AppError::Invalid);
        }
        let version = r.byte()?;
        if !matches!(version, 1..=8) {
            return Err(AppError::Invalid);
        }
        let viewport = if version >= 7 {
            Some(r.viewport()?)
        } else {
            None
        };
        let scroll = if version >= 7 {
            match r.byte()? {
                0 => None,
                1 => Some(ScrollWindow {
                    offset: u32::from_le_bytes(
                        r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                    content_height: u32::from_le_bytes(
                        r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                    window_start: u32::from_le_bytes(
                        r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                }),
                _ => return Err(AppError::Invalid),
            }
        } else {
            None
        };
        let chrome = if version >= 3 {
            let bits = r.byte()?;
            if version == 3 && bits & !3 != 0 {
                return Err(AppError::Invalid);
            }
            ViewChrome::from_bits(bits)?
        } else {
            ViewChrome::default()
        };
        let navigation = if version >= 5 {
            let route = r.word()?;
            let parent = r.word()?;
            let change = match r.byte()? {
                0 => NavigationChange::Keep,
                1 => NavigationChange::Push,
                2 => NavigationChange::Replace,
                3 => NavigationChange::Pop,
                4 => NavigationChange::Reset,
                _ => return Err(AppError::Invalid),
            };
            if route == 0 && version == 5 {
                return Err(AppError::Invalid);
            }
            Navigation {
                route,
                parent,
                change,
            }
        } else {
            Navigation::default()
        };
        let mut scene = Self {
            viewport,
            scroll,
            navigation,
            chrome,
            title: r.text()?,
            ..Self::default()
        };
        let count = r.byte()? as usize;
        if count > NODE_CAPACITY {
            return Err(AppError::Capacity);
        }
        for slot in scene.nodes.iter_mut().take(count) {
            let id = r.word()?;
            let kind = match r.byte()? {
                0 => NodeKind::Label,
                1 => NodeKind::Button,
                2 => NodeKind::TextInput,
                3 => NodeKind::Progress,
                4 if version >= 2 => NodeKind::Surface,
                5 if version >= 2 => NodeKind::Text,
                6 if version >= 2 => NodeKind::Symbol,
                7 if version >= 2 => NodeKind::Action,
                8 if version >= 2 => NodeKind::Row,
                9 if version >= 2 => NodeKind::TextArea,
                10 if version >= 2 => NodeKind::Key,
                11 if version >= 2 => NodeKind::PhoneInput,
                12 if version >= 2 => NodeKind::Field,
                13 if version >= 6 => NodeKind::Vector,
                14 if version >= 8 => NodeKind::Canvas,
                15 if version >= 8 => NodeKind::Command,
                _ => return Err(AppError::Invalid),
            };
            *slot = Some(Node {
                id,
                kind,
                x: r.word()?,
                y: r.word()?,
                width: r.word()?,
                height: r.word()?,
                value: r.word()?,
                text: r.text()?,
            });
        }
        if version >= 6 {
            let count = usize::from(r.byte()?);
            if count > crate::vector::ANIMATION_CAPACITY {
                return Err(AppError::Capacity);
            }
            for entry in scene.animations.iter_mut().take(count) {
                use crate::vector::{Animation, Control};
                let node = r.word()?;
                let generation = r.word()?;
                let kind = r.byte()?;
                let time =
                    u32::from_le_bytes(r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?);
                let control = match (kind, time) {
                    (0, 0) => Control::Play,
                    (1, 0) => Control::Pause,
                    (2, 0) => Control::Resume,
                    (3, t) => Control::Seek(t),
                    (4, 0) => Control::Stop,
                    _ => return Err(AppError::Invalid),
                };
                *entry = Some(Animation {
                    node,
                    generation,
                    control,
                });
            }
        }
        r.finish()?;
        scene.validate()?;
        Ok(scene)
    }
}
impl AppEvent {
    pub fn encode(self, out: &mut [u8]) -> Result<usize, AppError> {
        let mut w = Writer { out, at: 0 };
        match self {
            Self::Pointer(sample) => {
                sample.validate()?;
                w.byte(12)?;
                w.word(sample.node)?;
                w.byte(sample.pointer)?;
                w.byte(sample.phase as u8)?;
                w.bytes(&sample.x.to_le_bytes())?;
                w.bytes(&sample.y.to_le_bytes())?;
                w.bytes(&sample.timestamp.to_le_bytes())?;
                w.bytes(&sample.viewport_revision.to_le_bytes())?;
                w.bytes(&sample.scene_generation.to_le_bytes())?;
            }
            Self::ViewportChanged(v) => {
                w.byte(10)?;
                w.viewport(v)?;
            }
            Self::ScrollWindow(offset) => {
                if offset > i32::MAX as u32 {
                    return Err(AppError::Invalid);
                }
                w.byte(11)?;
                w.bytes(&offset.to_le_bytes())?;
            }
            Self::Start => w.byte(0)?,
            Self::Resume => w.byte(1)?,
            Self::Suspend => w.byte(2)?,
            Self::Stop => w.byte(3)?,
            Self::Activate(id) => {
                w.byte(4)?;
                w.word(id)?;
            }
            Self::TextChanged(id, text) => {
                w.byte(5)?;
                w.word(id)?;
                w.text(text)?;
            }
            Self::ServiceReady(id) => {
                w.byte(6)?;
                w.bytes(&id.to_le_bytes())?;
            }
            Self::ActionResult(value) => {
                w.byte(9)?;
                let mut bytes = zeroize::Zeroizing::new([0; crate::actions::COMPLETION_BYTES]);
                let n = value.encode(&mut bytes[..])?;
                w.bytes(&bytes[..n])?;
            }
            Self::Back => w.byte(7)?,
            Self::Invoke(invocation) => {
                if invocation.action == 0 {
                    return Err(AppError::Invalid);
                }
                w.byte(8)?;
                w.word(invocation.action)?;
                w.bytes(invocation.payload())?;
            }
        }
        Ok(w.at)
    }
    pub fn decode(input: &[u8]) -> Result<Self, AppError> {
        if input.len() > EVENT_BYTES {
            return Err(AppError::Capacity);
        }
        let mut r = Reader { input, at: 0 };
        let event = match r.byte()? {
            12 => {
                use super::segmented::{PointerPhase, PointerSample};
                let node = r.word()?;
                let pointer = r.byte()?;
                let phase = match r.byte()? {
                    0 => PointerPhase::Down,
                    1 => PointerPhase::Move,
                    2 => PointerPhase::Up,
                    3 => PointerPhase::Cancel,
                    _ => return Err(AppError::Invalid),
                };
                let sample = PointerSample {
                    node,
                    pointer,
                    phase,
                    x: i32::from_le_bytes(r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?),
                    y: i32::from_le_bytes(r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?),
                    timestamp: u64::from_le_bytes(
                        r.bytes(8)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                    viewport_revision: u32::from_le_bytes(
                        r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                    scene_generation: u64::from_le_bytes(
                        r.bytes(8)?.try_into().map_err(|_| AppError::Invalid)?,
                    ),
                };
                sample.validate()?;
                Self::Pointer(sample)
            }
            10 => Self::ViewportChanged(r.viewport()?),
            11 => {
                let offset =
                    u32::from_le_bytes(r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?);
                if offset > i32::MAX as u32 {
                    return Err(AppError::Invalid);
                }
                Self::ScrollWindow(offset)
            }
            0 => Self::Start,
            1 => Self::Resume,
            2 => Self::Suspend,
            3 => Self::Stop,
            4 => Self::Activate(r.word()?),
            5 => Self::TextChanged(r.word()?, r.text()?),
            6 => Self::ServiceReady(u32::from_le_bytes(
                r.bytes(4)?.try_into().map_err(|_| AppError::Invalid)?,
            )),
            7 => Self::Back,
            9 => {
                let n = r.input.len() - r.at;
                Self::ActionResult(crate::actions::Completion::decode(r.bytes(n)?)?)
            }
            8 => {
                let action = r.word()?;
                if action == 0 {
                    return Err(AppError::Invalid);
                }
                let remaining = r.input.len() - r.at;
                Self::Invoke(crate::actions::Invocation::from_payload(
                    action,
                    r.bytes(remaining)?,
                )?)
            }
            _ => return Err(AppError::Invalid),
        };
        r.finish()?;
        Ok(event)
    }
}

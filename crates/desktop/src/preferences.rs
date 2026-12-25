//! Bounded local preferences. This format never contains credentials, grants,
//! connection state, widget values or executable instructions.
use crate::{
    Desktop, FAVORITE_CAPACITY, SHORTCUT_CAPACITY,
    account::Profile,
    catalog::{AppId, Control},
    data::{Field, Kind},
    widgets::{self, Accent, Plan, Presentation, Widget},
};
use gen_app_contract::AppError;
pub const MAX_BYTES: usize = gen_app_contract::DESKTOP_PREFERENCES_MAX_BYTES;
const _: () = assert!(
    17 + crate::controls::GRID_CAPACITY / 2
        + crate::appearance::Visual::ENCODED_BYTES
        + crate::orbit::MAX_BYTES
        + widgets::CAPACITY * (43 + widgets::tags::MAX_BYTES)
        <= MAX_BYTES
);

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        let bytes = self.0.get(..n).ok_or(AppError::Invalid)?;
        self.0 = &self.0[n..];
        Ok(bytes)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn id(&mut self) -> Result<AppId, AppError> {
        Ok(AppId(
            self.take(32)?.try_into().map_err(|_| AppError::Invalid)?,
        ))
    }
}
impl Desktop {
    pub fn encode_preferences(
        &self,
        output: &mut [u8; MAX_BYTES],
        reduced_motion: bool,
        contrast: bool,
    ) -> usize {
        output.fill(0);
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            output[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        // Emit version 12 while representable so existing profiles remain byte-stable.
        let extended = self.terminal_startup || self.orbit.contains(AppId::Terminal);
        put(if extended { b"OGDP\x0d" } else { b"OGDP\x0c" });
        put(&[
            u8::from(reduced_motion)
                | (u8::from(self.terminal_startup) << 4)
                | (u8::from(contrast) << 1)
                | ((self.navigation_animation as u8) << 2),
            self.brightness,
            if self.account.profile() == Profile::LocalOnly {
                0
            } else {
                1
            },
        ]);
        for control in *self.shortcuts() {
            put(&[control.map_or(255, |c| {
                Control::ALL.iter().position(|v| *v == c).unwrap_or(255) as u8
            })]);
        }
        let mut tree_bytes = [0; crate::orbit::MAX_BYTES];
        let tree_len = self.orbit.encode(&mut tree_bytes);
        put(&(tree_len as u16).to_le_bytes());
        put(&tree_bytes[..tree_len]);
        for widget in self.widgets.items() {
            match widget {
                None => put(&[0]),
                Some(w) => {
                    put(&[1]);
                    match w.field {
                        Field::Application(id, index, kind) => {
                            put(&[255]);
                            put(&id.0);
                            put(&[
                                index,
                                match kind {
                                    Kind::Text => 0,
                                    Kind::Number => 1,
                                    Kind::Flag => 2,
                                },
                            ]);
                        }
                        field => put(&[field.builtin_index().unwrap_or(255) as u8]),
                    }
                    put(&[
                        match w.presentation {
                            Presentation::Metric => 0,
                            Presentation::Text => 1,
                            Presentation::Gauge => 2,
                        },
                        match w.accent {
                            Accent::Mint => 0,
                            Accent::Lavender => 1,
                            Accent::Amber => 2,
                        },
                        w.cell,
                        w.span,
                        w.height,
                        w.stack,
                    ]);
                    put(&[w.tags.encoded().len() as u8]);
                    put(w.tags.encoded());
                }
            }
        }
        // Twelve identities and an empty sentinel fit in a nibble. Retain all
        // 64 destinations while making room for colours in the same 4 KiB cap.
        const {
            assert!(Control::ALL.len() <= 15 && crate::controls::GRID_CAPACITY.is_multiple_of(2));
        }
        for pair in self.controls.grid().chunks_exact(2) {
            let value = |control: Option<Control>| {
                control.map_or(15, |control| {
                    Control::ALL.iter().position(|c| *c == control).unwrap() as u8
                })
            };
            put(&[value(pair[0]) | value(pair[1]) << 4]);
        }
        put(&[self.handedness as u8, self.glass_refraction()]);
        put(&self.appearance.encode());
        at
    }
    pub fn decode_preferences(bytes: &[u8]) -> Result<(Self, bool, bool), AppError> {
        if bytes.len() > MAX_BYTES {
            return Err(AppError::Capacity);
        }
        let mut r = Reader(bytes);
        if r.take(4)? != b"OGDP" {
            return Err(AppError::Invalid);
        }
        let version = r.byte()?;
        if !matches!(version, 1..=13) {
            return Err(AppError::Invalid);
        }
        let flags = r.byte()?;
        if flags
            & !(if version >= 13 {
                31
            } else if version >= 3 {
                15
            } else {
                3
            })
            != 0
        {
            return Err(AppError::Invalid);
        }
        let animation = match (flags >> 2) & 3 {
            0 => crate::appearance::NavigationAnimation::Slide,
            1 => crate::appearance::NavigationAnimation::Fade,
            2 => crate::appearance::NavigationAnimation::None,
            _ => return Err(AppError::Invalid),
        };
        let brightness = r.byte()?;
        if !(35..=100).contains(&brightness) {
            return Err(AppError::Invalid);
        }
        let profile = match r.byte()? {
            0 => Profile::LocalOnly,
            1 => Profile::CloudOptional,
            _ => return Err(AppError::Invalid),
        };
        let mut shortcuts = [None; SHORTCUT_CAPACITY];
        for i in 0..shortcuts.len() {
            let byte = r.byte()?;
            if byte != 255 {
                if version < 12 && byte >= 12 {
                    return Err(AppError::Invalid);
                }
                let value = *Control::ALL.get(byte as usize).ok_or(AppError::Invalid)?;
                if shortcuts[..i].contains(&Some(value)) {
                    return Err(AppError::Invalid);
                }
                shortcuts[i] = Some(value);
            }
        }
        let orbit = if version == 1 {
            let mut favorites = [None; FAVORITE_CAPACITY];
            for i in 0..favorites.len() {
                match r.byte()? {
                    0 => {}
                    1 => {
                        let id = r.id()?;
                        if id == AppId([0; 32]) || favorites[..i].contains(&Some(id)) {
                            return Err(AppError::Invalid);
                        }
                        favorites[i] = Some(id);
                    }
                    _ => return Err(AppError::Invalid),
                }
            }
            crate::orbit::Tree::legacy(favorites).map_err(|_| AppError::Invalid)?
        } else {
            let len =
                u16::from_le_bytes(r.take(2)?.try_into().map_err(|_| AppError::Invalid)?) as usize;
            let bytes = r.take(len)?;
            if version >= 5 {
                crate::orbit::Tree::decode_v5(bytes)
            } else {
                crate::orbit::Tree::decode(bytes)
            }
            .map_err(|_| AppError::Invalid)?
        };
        let mut plan = Plan {
            version: if version >= 8 { widgets::VERSION } else { 1 },
            items: [None; widgets::CAPACITY],
        };
        for widget in &mut plan.items {
            match r.byte()? {
                0 => {}
                1 => {
                    let tag = r.byte()?;
                    let field = if tag == 255 {
                        let id = r.id()?;
                        let index = r.byte()?;
                        let kind = match r.byte()? {
                            0 => Kind::Text,
                            1 => Kind::Number,
                            2 => Kind::Flag,
                            _ => return Err(AppError::Invalid),
                        };
                        if id.reserved() || index as usize >= gen_app_contract::FIELD_CAPACITY {
                            return Err(AppError::Invalid);
                        }
                        Field::Application(id, index, kind)
                    } else {
                        *Field::ALL.get(tag as usize).ok_or(AppError::Invalid)?
                    };
                    let presentation = match r.byte()? {
                        0 => Presentation::Metric,
                        1 => Presentation::Text,
                        2 => Presentation::Gauge,
                        _ => return Err(AppError::Invalid),
                    };
                    let accent = match r.byte()? {
                        0 => Accent::Mint,
                        1 => Accent::Lavender,
                        2 => Accent::Amber,
                        _ => return Err(AppError::Invalid),
                    };
                    *widget = Some(Widget {
                        field,
                        presentation,
                        accent,
                        cell: r.byte()?,
                        span: r.byte()?,
                        height: if version >= 8 { r.byte()? } else { 2 },
                        stack: if version >= 8 { r.byte()? } else { 0 },
                        tags: if version >= 9 {
                            let len = usize::from(r.byte()?);
                            widgets::Tags::decode(r.take(len)?).map_err(|_| AppError::Invalid)?
                        } else {
                            widgets::Tags::EMPTY
                        },
                    });
                }
                _ => return Err(AppError::Invalid),
            }
        }
        let controls = if version >= 7 {
            let mut grid = [None; crate::controls::GRID_CAPACITY];
            for pair in grid.chunks_mut(if version >= 10 { 2 } else { 1 }) {
                let packed = r.byte()?;
                for (i, slot) in pair.iter_mut().enumerate() {
                    let value = if version >= 10 {
                        (packed >> (i * 4)) & 15
                    } else {
                        packed
                    };
                    if value != if version >= 10 { 15 } else { 255 } {
                        *slot = Some(*Control::ALL.get(value as usize).ok_or(AppError::Invalid)?);
                    }
                }
            }
            // The new control is appended to the stable wire catalogue. Old
            // layouts retain every occupied/empty cell; use the first free one.
            if version < 12 {
                if shortcuts.contains(&Some(Control::EnergySaver))
                    || grid.contains(&Some(Control::EnergySaver))
                {
                    return Err(AppError::Invalid);
                }
                let index = if grid[7].is_none() {
                    7
                } else {
                    grid.iter()
                        .position(Option::is_none)
                        .ok_or(AppError::Capacity)?
                };
                grid[index] = Some(Control::EnergySaver);
            }
            crate::controls::Arrangement::restore_grid(shortcuts, grid)
        } else {
            let mut order = Control::ALL;
            if version >= 6 {
                for control in &mut order[..12] {
                    let byte = r.byte()?;
                    if byte >= 12 {
                        return Err(AppError::Invalid);
                    }
                    *control = *Control::ALL.get(byte as usize).ok_or(AppError::Invalid)?;
                }
            }
            crate::controls::Arrangement::restore(shortcuts, order)
        }
        .ok_or(AppError::Invalid)?;
        let handedness = if version >= 5 {
            match r.byte()? {
                0 => crate::Handedness::Right,
                1 => crate::Handedness::Left,
                _ => return Err(AppError::Invalid),
            }
        } else {
            crate::Handedness::Right
        };
        let refraction = if version >= 4 {
            r.byte()?
        } else {
            45 // Preserve the visual preference of pre-refraction settings.
        };
        let appearance = if version >= 10 {
            crate::appearance::Visual::decode(
                refraction,
                r.take(if version >= 11 {
                    crate::appearance::Visual::ENCODED_BYTES
                } else {
                    crate::appearance::Visual::LEGACY_BYTES
                })?,
            )
            .ok_or(AppError::Invalid)?
        } else {
            let mut visual = crate::appearance::Visual::DEFAULT;
            visual.glass = crate::appearance::GlassStyle::historical().with_refraction(refraction);
            visual
        };
        if refraction > 100 || !r.0.is_empty() {
            return Err(AppError::Invalid);
        }
        let mut desktop = Self::new();
        desktop.widgets.apply(plan).map_err(|_| AppError::Invalid)?;
        desktop.controls = controls;
        if (version == 13) != (flags & 16 != 0 || orbit.contains(AppId::Terminal)) {
            return Err(AppError::Invalid);
        }
        desktop.orbit = orbit;
        desktop.brightness = brightness;
        desktop.navigation_animation = animation;
        desktop.appearance = appearance;
        desktop.terminal_startup = flags & 16 != 0;
        desktop.handedness = handedness;
        desktop.account.set_profile(profile);
        Ok((desktop, flags & 1 != 0, flags & 2 != 0))
    }
}

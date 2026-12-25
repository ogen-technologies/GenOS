//! Borrowed scene traversal shared by native and virtual GPU encoders.
//! No sorting: painter order and every Begin/Blur barrier remain exact.
use crate::instance::{self, Pipeline};
use crate::{Command, Draw, GraphicsError, ImageId, MAX_COMMANDS, Primitive};

pub const WHITE: ImageId = ImageId(8);

/// The common sampler for geometry without an image is the system white pixel.
pub const fn source(draw: &Draw) -> ImageId {
    match draw.primitive {
        Primitive::Glyph
        | Primitive::Image
        | Primitive::Glass
        | Primitive::Backdrop
        | Primitive::Layer => draw.image,
        _ => WHITE,
    }
}

/// Both optical inputs participate in batch identity and resource validation.
pub const fn secondary_source(draw: &Draw) -> ImageId {
    match draw.primitive {
        Primitive::Glass => crate::glass::filtered_source(draw),
        Primitive::Backdrop => ImageId::FROST,
        _ => source(draw),
    }
}

/// Quality aliases belong to the shared resource ABI, not a GPU protocol.
pub fn texture_key(id: ImageId, divisor: u8) -> Result<usize, GraphicsError> {
    if !matches!(divisor, 4 | 8 | 16) || (id.0 > 15 && !id.presentation()) {
        return Err(GraphicsError::Invalid);
    }
    Ok(usize::from(id.0)
        + if matches!(id.0, 2 | 3 | 7) {
            match divisor {
                8 => 16,
                16 => 32,
                _ => 0,
            }
        } else {
            0
        })
}

#[derive(Clone, Copy)]
pub struct Draws<'a> {
    commands: &'a [Command],
    pipeline: Pipeline,
    source: ImageId,
    secondary_source: ImageId,
}
impl<'a> Draws<'a> {
    pub fn draws(self) -> impl ExactSizeIterator<Item = Draw> + 'a {
        self.commands.iter().map(|command| match *command {
            Command::Draw(draw) => draw,
            _ => unreachable!("private draw-only slice"),
        })
    }
    pub const fn len(self) -> usize {
        self.commands.len()
    }
    pub const fn is_empty(self) -> bool {
        self.commands.is_empty()
    }
    pub const fn pipeline(self) -> Pipeline {
        self.pipeline
    }
    pub const fn source(self) -> ImageId {
        self.source
    }
    pub const fn secondary_source(self) -> ImageId {
        self.secondary_source
    }

    /// True only when every layer maps destination pixel centres exactly to
    /// source texel centres. A nearest sampler then preserves the existing
    /// texels, including their antialiasing; fractional motion and rescaling
    /// still require linear filtering. Extents exclude letterbox margins.
    pub fn pixel_aligned_layers(
        self,
        logical: [u32; 2],
        source_extent: [u32; 2],
        target_extent: [u32; 2],
    ) -> bool {
        if self.pipeline != Pipeline::Layer
            || source_extent != target_extent
            || logical.contains(&0)
            || source_extent.contains(&0)
        {
            return false;
        }
        self.draws().all(|draw| {
            if draw.bounds.w <= 0
                || draw.bounds.h <= 0
                || draw.bounds.w != draw.source.w
                || draw.bounds.h != draw.source.h
            {
                return false;
            }
            [
                i64::from(draw.bounds.x) - i64::from(draw.source.x),
                i64::from(draw.bounds.y) - i64::from(draw.source.y),
            ]
            .into_iter()
            .zip(source_extent)
            .zip(logical)
            .all(|((delta, pixels), units)| {
                delta
                    .checked_mul(i64::from(pixels))
                    .is_some_and(|offset| offset % i64::from(units) == 0)
            })
        })
    }
}

#[derive(Clone, Copy)]
pub enum Step<'a> {
    Draw(Draws<'a>),
    Begin {
        target: ImageId,
        clear: u32,
    },
    Blur {
        source: ImageId,
        target: ImageId,
        radius: u8,
        divisor: u8,
    },
}

pub struct Batches<'a> {
    commands: &'a [Command],
    maximum: usize,
}
impl<'a> Batches<'a> {
    pub fn new(commands: &'a [Command], maximum: usize) -> Result<Self, GraphicsError> {
        if commands.len() > MAX_COMMANDS || maximum == 0 || maximum > MAX_COMMANDS {
            return Err(GraphicsError::Capacity);
        }
        Ok(Self { commands, maximum })
    }
}
impl<'a> Iterator for Batches<'a> {
    type Item = Step<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let first = *self.commands.first()?;
        let (step, count) = match first {
            Command::Begin { target, clear } => (Step::Begin { target, clear }, 1),
            Command::Blur {
                source,
                target,
                radius,
                divisor,
            } => (
                Step::Blur {
                    source,
                    target,
                    radius,
                    divisor,
                },
                1,
            ),
            Command::Draw(draw) => {
                let pipeline = instance::pipeline(&draw);
                let source = source(&draw);
                let secondary_source = secondary_source(&draw);
                let mut count = 1;
                while count < self.commands.len().min(self.maximum) {
                    let Command::Draw(next) = &self.commands[count] else {
                        break;
                    };
                    if instance::pipeline(next) != pipeline
                        || self::source(next) != source
                        || self::secondary_source(next) != secondary_source
                    {
                        break;
                    }
                    count += 1;
                }
                (
                    Step::Draw(Draws {
                        commands: &self.commands[..count],
                        pipeline,
                        source,
                        secondary_source,
                    }),
                    count,
                )
            }
        };
        self.commands = &self.commands[count..];
        Some(step)
    }
}

//! In-place transitions for sibling content under stationary navigation.
//! Only bounded route identities and poses are retained, never pixels or scenes.
use super::{Animation, Direction, Motion, Spec};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ContentLayer<R> {
    pub route: R,
    /// Q10 coverage. All layers always sum to 1024, including interruptions.
    pub weight: i32,
    pub y: i32,
}

#[derive(Clone, Copy)]
pub(crate) struct ContentMotion<R, const N: usize> {
    from: [Option<ContentLayer<R>>; N],
    target: R,
    clock: Motion<()>,
}

impl<R: Copy + Eq, const N: usize> ContentMotion<R, N> {
    pub fn new(from: R, to: R, spec: Spec, now: u64) -> Self {
        let mut layers = [None; N];
        assert!(N >= 2);
        layers[0] = Some(ContentLayer {
            route: from,
            weight: 1024,
            y: 0,
        });
        layers[1] = Some(ContentLayer {
            route: to,
            weight: 0,
            y: if spec.animation == Animation::Slide {
                12
            } else {
                0
            },
        });
        Self {
            from: layers,
            target: to,
            clock: Motion::new((), (), Direction::Forward, spec, now),
        }
    }

    pub fn active(&self, now: u64) -> bool {
        self.clock.active(now)
    }

    pub fn layers(&self, now: u64) -> [Option<ContentLayer<R>>; N] {
        let p = if self.clock.spec.animation == Animation::None {
            1024
        } else {
            self.clock.progress(now)
        };
        let drift = if self.clock.spec.animation == Animation::Slide {
            -12
        } else {
            0
        };
        let mut result = self.from;
        let mut total = 0;
        let mut target = 0;
        for (index, entry) in result.iter_mut().enumerate() {
            let Some(layer) = entry else { continue };
            let selected = layer.route == self.target;
            if selected {
                target = index;
            }
            layer.weight = layer.weight * (1024 - p) / 1024 + if selected { p } else { 0 };
            layer.y = crate::launcher_space::mix(layer.y, if selected { 0 } else { drift }, p);
            total += layer.weight;
        }
        // Keep the rounding remainder on the destination, not on an extra
        // surface. This also makes a retarget at this timestamp pixel-stable.
        if let Some(layer) = &mut result[target] {
            layer.weight += 1024 - total;
        }
        result
    }

    /// Preserve every visible pose. A full owner must settle explicitly rather
    /// than allocate another layer; callers size this for their route domain.
    pub fn retarget(&mut self, route: R, now: u64) -> bool {
        if route == self.target {
            return true;
        }
        let mut from = self.layers(now);
        for entry in &mut from {
            if entry.is_some_and(|layer| layer.weight == 0) {
                *entry = None;
            }
        }
        if !from.iter().flatten().any(|layer| layer.route == route) {
            let Some(slot) = from.iter_mut().find(|slot| slot.is_none()) else {
                return false;
            };
            *slot = Some(ContentLayer {
                route,
                weight: 0,
                y: if self.clock.spec.animation == Animation::Slide {
                    12
                } else {
                    0
                },
            });
        }
        self.from = from;
        self.target = route;
        self.clock = Motion::new((), (), Direction::Forward, self.clock.spec, now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_retarget_and_reversal_keep_every_visible_pose_and_total_coverage() {
        for animation in [Animation::Slide, Animation::Fade] {
            let mut motion = ContentMotion::<_, 4>::new(0, 1, Spec::new(animation, 200), 100);
            for (now, target) in [(120, 2), (130, 0), (150, 3), (180, 1)] {
                let before = motion.layers(now);
                assert!(motion.retarget(target, now));
                let after = motion.layers(now);
                for layer in before.into_iter().flatten().filter(|l| l.weight > 0) {
                    assert_eq!(
                        after.iter().flatten().find(|l| l.route == layer.route),
                        Some(&layer)
                    );
                }
                for sample in now..now + 200 {
                    let layers = motion.layers(sample);
                    assert_eq!(layers.iter().flatten().map(|l| l.weight).sum::<i32>(), 1024);
                    assert!(
                        layers
                            .iter()
                            .flatten()
                            .all(|l| (0..=1024).contains(&l.weight) && (-12..=12).contains(&l.y))
                    );
                }
            }
            assert!(!motion.active(380));
            let layers = motion.layers(380);
            let mut visible = layers.into_iter().flatten().filter(|l| l.weight > 0);
            assert_eq!(
                visible.next(),
                Some(ContentLayer {
                    route: 1,
                    weight: 1024,
                    y: 0
                })
            );
            assert_eq!(visible.next(), None);
        }
    }

    #[test]
    fn capacity_exhaustion_leaves_the_current_transition_intact() {
        let mut motion = ContentMotion::<_, 2>::new(0, 1, Spec::default(), 0);
        let before = motion.layers(20);
        assert!(!motion.retarget(2, 20));
        assert_eq!(motion.layers(20), before);
    }
}
